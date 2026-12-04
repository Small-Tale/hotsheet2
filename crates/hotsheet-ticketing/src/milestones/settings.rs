use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{MilestoneError, MilestoneRegistry, io_error, is_milestone_id};

const ORDER_FILE: &str = "order.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MilestoneSettingsRow {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MilestoneSettingsSnapshot {
    pub milestones: Vec<MilestoneSettingsRow>,
    pub pinned_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MilestoneOrderPlacement {
    Before,
    After,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MilestoneOrderMove {
    pub milestone_id: String,
    pub target_id: String,
    pub placement: MilestoneOrderPlacement,
}

/// A view of the shared registry and one authenticated checkout viewer's local pins.
pub struct MilestonePreferences<'a> {
    registry: &'a MilestoneRegistry,
    pins: PathBuf,
}

impl MilestoneRegistry {
    pub fn preferences(
        &self,
        machine_home: &Path,
        checkout_id: &str,
        requester: &str,
    ) -> MilestonePreferences<'_> {
        let scope = format!("{checkout_id}\0{requester}");
        let digest = format!("{:x}", Sha256::digest(scope.as_bytes()));
        MilestonePreferences {
            registry: self,
            pins: machine_home
                .join("milestone-pins")
                .join(format!("{digest}.json")),
        }
    }
}

impl MilestonePreferences<'_> {
    pub fn snapshot(&self) -> Result<MilestoneSettingsSnapshot, MilestoneError> {
        Ok(snapshot(
            self.ordered()?,
            &read_ids(&self.pins).map_err(io_error(&self.pins))?,
        ))
    }

    pub fn set_pin(
        &self,
        id: &str,
        pinned: bool,
    ) -> Result<MilestoneSettingsSnapshot, MilestoneError> {
        self.registry.locked(|| {
            let rows = self.ordered()?;
            position(&rows, id)?;
            let mut pins = read_ids(&self.pins).map_err(io_error(&self.pins))?;
            let previous = pins.iter().position(|pin| pin == id);
            match (pinned, previous) {
                (true, None) => pins.push(id.to_owned()),
                (false, Some(index)) => {
                    pins.remove(index);
                }
                _ => return Ok(snapshot(rows, &pins)),
            }
            let directory = self
                .pins
                .parent()
                .expect("pins have a private data directory");
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(directory).map_err(io_error(directory))?;
            write_ids(&self.pins, &pins)?;
            Ok(snapshot(rows, &pins))
        })
    }

    /// Apply a relative move to the latest shared order while holding the registry lock.
    /// The changed flag lets the HTTP writer publish one checkout invalidation.
    pub fn reorder(
        &self,
        movement: &MilestoneOrderMove,
    ) -> Result<(MilestoneSettingsSnapshot, bool), MilestoneError> {
        let (snapshot, changed) = self.registry.locked(|| {
            let mut rows = self.ordered()?;
            let from = position(&rows, &movement.milestone_id)?;
            let target = position(&rows, &movement.target_id)?;
            let pins = read_ids(&self.pins).map_err(io_error(&self.pins))?;
            if from == target {
                return Ok((snapshot(rows, &pins), false));
            }
            let destination = target - usize::from(from < target)
                + usize::from(movement.placement == MilestoneOrderPlacement::After);
            if from == destination {
                return Ok((snapshot(rows, &pins), false));
            }
            let row = rows.remove(from);
            rows.insert(destination, row);
            let ids = rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
            write_ids(&self.registry.dir().join(ORDER_FILE), &ids)?;
            Ok((snapshot(rows, &pins), true))
        })?;
        if changed {
            self.registry.written("Reorder milestones");
        }
        Ok((snapshot, changed))
    }

    fn ordered(&self) -> Result<Vec<MilestoneSettingsRow>, MilestoneError> {
        let path = self.registry.dir().join(ORDER_FILE);
        let ids = read_ids(&path).map_err(|error| {
            if error.kind() == io::ErrorKind::InvalidData {
                MilestoneError::Conflict {
                    file: format!("{}/{ORDER_FILE}", super::MILESTONE_REGISTRY_DIR),
                    detail: "does not contain a valid milestone order".into(),
                }
            } else {
                io_error(&path)(error)
            }
        })?;
        let ranks: HashMap<_, _> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), index))
            .collect();
        let mut milestones: Vec<_> = self
            .registry
            .list()?
            .into_iter()
            .map(|item| MilestoneSettingsRow {
                id: item.id,
                title: item.title,
            })
            .collect();
        // Stable sorting leaves every unranked item in the registry's canonical order.
        milestones.sort_by_key(|item| ranks.get(item.id.as_str()).copied().unwrap_or(usize::MAX));
        Ok(milestones)
    }
}

fn position(rows: &[MilestoneSettingsRow], id: &str) -> Result<usize, MilestoneError> {
    rows.iter()
        .position(|row| row.id == id)
        .ok_or_else(|| MilestoneError::NotFound(id.into()))
}

fn snapshot(rows: Vec<MilestoneSettingsRow>, pins: &[String]) -> MilestoneSettingsSnapshot {
    let pins: HashSet<_> = pins.iter().map(String::as_str).collect();
    let pinned_ids = rows
        .iter()
        .filter(|row| pins.contains(row.id.as_str()))
        .map(|row| row.id.clone())
        .collect();
    MilestoneSettingsSnapshot {
        milestones: rows,
        pinned_ids,
    }
}

fn read_ids(path: &Path) -> io::Result<Vec<String>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let ids: Vec<String> = serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut seen = HashSet::new();
    if ids
        .iter()
        .any(|id| !is_milestone_id(id) || !seen.insert(id))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected unique milestone ids",
        ));
    }
    Ok(ids)
}

fn write_ids(path: &Path, ids: &[impl Serialize]) -> Result<(), MilestoneError> {
    let mut bytes =
        serde_json::to_vec_pretty(ids).map_err(|error| io_error(path)(io::Error::other(error)))?;
    bytes.push(b'\n');
    crate::store::write_file_atomically(path, &bytes).map_err(io_error(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn move_before(milestone_id: &str, target_id: &str) -> MilestoneOrderMove {
        MilestoneOrderMove {
            milestone_id: milestone_id.into(),
            target_id: target_id.into(),
            placement: MilestoneOrderPlacement::Before,
        }
    }

    #[test]
    fn hs2_p6y5bn_pins_stay_private_across_viewers_projects_and_reopen() {
        let project = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let registry = MilestoneRegistry::for_checkout(project.path());
        let alpha = registry.create("Alpha", None, None).unwrap();
        let beta = registry.create("Beta", None, None).unwrap();
        registry
            .close(&beta.id, super::super::CloseReason::Completed)
            .unwrap();
        let owner = registry.preferences(home.path(), "project-a", "local");
        let remote = registry.preferences(home.path(), "project-a", "browser-fixture");

        assert_eq!(
            owner.set_pin(&beta.id, true).unwrap().pinned_ids,
            [beta.id.as_str()]
        );
        assert_eq!(
            owner.set_pin(&beta.id, true).unwrap().pinned_ids,
            [beta.id.as_str()]
        );
        assert_eq!(
            remote.set_pin(&alpha.id, true).unwrap().pinned_ids,
            [alpha.id.as_str()]
        );
        assert_eq!(owner.snapshot().unwrap().pinned_ids, [beta.id.as_str()]);
        assert!(
            registry
                .preferences(home.path(), "project-b", "local")
                .snapshot()
                .unwrap()
                .pinned_ids
                .is_empty()
        );
        let reopened = MilestoneRegistry::for_checkout(project.path());
        let owner = reopened.preferences(home.path(), "project-a", "local");
        assert_eq!(owner.snapshot().unwrap().pinned_ids, [beta.id.as_str()]);
        assert!(
            owner
                .set_pin(&beta.id, false)
                .unwrap()
                .pinned_ids
                .is_empty()
        );
        assert!(
            owner
                .set_pin(&beta.id, false)
                .unwrap()
                .pinned_ids
                .is_empty()
        );
        assert!(matches!(
            owner.set_pin("ZZZZZZZZZZ", true),
            Err(MilestoneError::NotFound(_))
        ));
        assert_eq!(remote.snapshot().unwrap().pinned_ids, [alpha.id.as_str()]);
    }

    #[test]
    fn hs2_p6y5bn_relative_writes_keep_concurrent_edits_and_preserve_conflicted_order() {
        let project = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let registry = MilestoneRegistry::for_checkout(project.path());
        let alpha = registry.create("Alpha", None, None).unwrap();
        let beta = registry.create("Beta", None, None).unwrap();
        let gamma = registry.create("Gamma", None, None).unwrap();
        let theta = registry.create("Theta", None, None).unwrap();
        let owner = registry.preferences(home.path(), "project", "local");
        let remote = registry.preferences(home.path(), "project", "browser-fixture");
        let order_path = registry.dir().join(ORDER_FILE);
        assert_eq!(
            owner
                .snapshot()
                .unwrap()
                .milestones
                .iter()
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Beta", "Gamma", "Theta"]
        );
        assert!(!order_path.exists());
        let second_first = move_before(&beta.id, &alpha.id);
        let fourth_third = move_before(&theta.id, &gamma.id);
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                start.wait();
                owner.reorder(&second_first).unwrap()
            });
            let second = scope.spawn(|| {
                start.wait();
                remote.reorder(&fourth_third).unwrap()
            });
            assert!(first.join().unwrap().1);
            assert!(second.join().unwrap().1);
        });
        let snapshot = owner.snapshot().unwrap();
        assert_eq!(
            snapshot
                .milestones
                .iter()
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>(),
            ["Beta", "Alpha", "Theta", "Gamma"]
        );
        assert_eq!(remote.snapshot().unwrap(), snapshot);
        assert_eq!(owner.reorder(&second_first).unwrap(), (snapshot, false));
        registry
            .create("A new unranked milestone", None, None)
            .unwrap();
        assert_eq!(
            owner.snapshot().unwrap().milestones.last().unwrap().title,
            "A new unranked milestone"
        );

        let conflicted = "<<<<<<< HEAD\n";
        fs::write(&order_path, conflicted).unwrap();
        assert!(matches!(
            owner.reorder(&second_first),
            Err(MilestoneError::Conflict { .. })
        ));
        assert_eq!(fs::read_to_string(order_path).unwrap(), conflicted);
    }
}
