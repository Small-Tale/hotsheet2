//! The Hot Sheet host that writes a claim (HS2-DQJPW0).
//!
//! Every server, CLI and MCP process on one machine shares a machine home (`HOTSHEET_HOME`). Its
//! `host-id` file holds one random, opaque ULID created on first use. Claims record it, so a
//! server that sees a claim through a synced Git ticket store can tell whether the claim came from
//! itself or from a separate Hot Sheet host, whose worker names are local to that machine. A
//! browser or phone attached to a server is not a host: its claims are made by that server.
//!
//! The id identifies nothing beyond the machine home: it is not a machine, user, or account id,
//! and it is not a secret.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use hotsheet_model::Ticket;

/// The machine-home file that holds the host id.
pub const HOST_ID_FILE: &str = "host-id";

/// Where a claim came from, relative to the reading host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimOrigin {
    /// A worker of this Hot Sheet host holds the claim.
    Local,
    /// A separate Hot Sheet host's worker holds the claim; its worker names are local to it.
    Remote,
}

/// This machine home's host id, created on first use. `None` when the home cannot hold it (for
/// example a read-only home): the claim is then simply recorded without a host. The id is
/// cached per machine home, so list conversions read the file once.
pub fn local_host_id() -> Option<String> {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(std::path::PathBuf, String)>> = Mutex::new(None);
    let home = crate::settings::hotsheet_home();
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((cached_home, id)) = cache.as_ref()
        && *cached_home == home
    {
        return Some(id.clone());
    }
    let id = host_id_in(&home)?;
    *cache = Some((home, id.clone()));
    Some(id)
}

/// The host id stored in `home`, creating it when absent. The id is published atomically
/// (HS2-XDCDC9): it is written and synced to a staged file, then hard-linked to `host-id`, so a
/// reader sees no file or the whole id, and every racing first creator returns the one id that
/// was linked first.
pub fn host_id_in(home: &Path) -> Option<String> {
    let path = home.join(HOST_ID_FILE);
    match read_settled(&path) {
        Stored::Id(id) => return Some(id),
        // Garbage, or a file left empty, is never replaced: the claim is recorded without a host.
        Stored::Empty | Stored::Invalid => return None,
        Stored::Absent => {}
    }
    std::fs::create_dir_all(home).ok()?;
    let id = hotsheet_model::Ulid::new().to_string();
    let staged = home.join(format!(".{HOST_ID_FILE}.{id}.tmp"));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .and_then(|mut file| {
            file.write_all(id.as_bytes())?;
            file.sync_all()
        });
    let linked = written.and_then(|()| std::fs::hard_link(&staged, &path));
    let _ = std::fs::remove_file(&staged); // reason: a leftover staged file is harmless and never read
    match linked {
        Ok(()) => Some(id),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => read(&path),
        // A filesystem without hard links keeps the exclusive create; its brief empty window is
        // waited out by readers.
        Err(_) => create_exclusive(&path, &id),
    }
}

fn create_exclusive(path: &Path, id: &str) -> Option<String> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(id.as_bytes()).ok()?;
            file.sync_all().ok()?;
            Some(id.to_owned())
        }
        Err(_) => read(path),
    }
}

/// Verify an existing host identity without creating one during authority checks.
pub(crate) fn is_local_host(host: &str) -> bool {
    read(&crate::settings::hotsheet_home().join(HOST_ID_FILE)).as_deref() == Some(host)
}

/// What a `host-id` file holds.
#[derive(Debug, PartialEq, Eq)]
enum Stored {
    Absent,
    /// Created but not yet written: an older build or the exclusive-create fallback mid-write.
    Empty,
    Id(String),
    Invalid,
}

fn stored(path: &Path) -> Stored {
    match std::fs::read_to_string(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Stored::Absent,
        Err(_) => Stored::Invalid,
        Ok(text) => {
            let id = text.trim();
            if id.is_empty() {
                Stored::Empty
            } else if id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                Stored::Id(id.to_owned())
            } else {
                Stored::Invalid
            }
        }
    }
}

/// How long an empty `host-id` is waited out before it reads as no host (HS2-XDCDC9).
const EMPTY_WAIT: std::time::Duration = std::time::Duration::from_millis(500);
const EMPTY_STEP: std::time::Duration = std::time::Duration::from_millis(5);

/// [`stored`], waiting out an empty file that another process is still writing.
fn read_settled(path: &Path) -> Stored {
    let deadline = std::time::Instant::now() + EMPTY_WAIT;
    loop {
        let found = stored(path);
        if found != Stored::Empty || std::time::Instant::now() >= deadline {
            return found;
        }
        std::thread::sleep(EMPTY_STEP);
    }
}

fn read(path: &Path) -> Option<String> {
    match read_settled(path) {
        Stored::Id(id) => Some(id),
        Stored::Absent | Stored::Empty | Stored::Invalid => None,
    }
}

/// The origin of `ticket`'s claim as seen by host `local`, or `None` when no claim is held or the
/// claim was written before hosts were recorded (its origin is unknown).
pub fn claim_origin(ticket: &Ticket, local: Option<&str>) -> Option<ClaimOrigin> {
    origin(
        ticket.claimed_by.as_deref(),
        ticket.claim_host.as_deref(),
        local,
    )
}

/// [`claim_origin`] over the indexed fields of a ticket row.
pub fn origin(
    claimed_by: Option<&str>,
    claim_host: Option<&str>,
    local: Option<&str>,
) -> Option<ClaimOrigin> {
    claimed_by?;
    let host = claim_host?;
    Some(if Some(host) == local {
        ClaimOrigin::Local
    } else {
        ClaimOrigin::Remote
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_dqjpw0_host_id_is_created_once_and_reused() {
        let home = tempfile::tempdir().unwrap();
        let first = host_id_in(home.path()).unwrap();
        assert_eq!(host_id_in(home.path()).as_deref(), Some(first.as_str()));
        assert_eq!(first.len(), 26);
        let other = tempfile::tempdir().unwrap();
        assert_ne!(host_id_in(other.path()).unwrap(), first);
        // An unreadable value is replaced only if the file is absent; garbage reads as none.
        std::fs::write(other.path().join(HOST_ID_FILE), "not valid!").unwrap();
        assert_eq!(host_id_in(other.path()), None);
    }

    /// HS2-XDCDC9: many processes starting on a fresh machine home at once all get one complete
    /// id, and a reader never sees a half-created file as "no host".
    #[test]
    fn hs2_xdcdc9_concurrent_first_creators_and_readers_agree_on_one_id() {
        use std::sync::{Arc, Barrier};
        for _ in 0..40 {
            let home = tempfile::tempdir().unwrap();
            let path = home.path().join(HOST_ID_FILE);
            let barrier = Arc::new(Barrier::new(24));
            let creators: Vec<_> = (0..16)
                .map(|_| {
                    let (home, barrier) = (home.path().to_owned(), barrier.clone());
                    std::thread::spawn(move || {
                        barrier.wait();
                        host_id_in(&home)
                    })
                })
                .collect();
            let readers: Vec<_> = (0..8)
                .map(|_| {
                    let (path, barrier) = (path.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        barrier.wait();
                        stored(&path)
                    })
                })
                .collect();
            let ids: Vec<_> = creators
                .into_iter()
                .map(|creator| creator.join().unwrap())
                .collect();
            let id = ids[0].clone().expect("a creator returns the id");
            assert_eq!(id.len(), 26);
            assert!(
                ids.iter()
                    .all(|other| other.as_deref() == Some(id.as_str())),
                "{ids:?}"
            );
            for reader in readers {
                // Without waiting, a reader sees no file or the whole id, never an empty one.
                match reader.join().unwrap() {
                    Stored::Absent => {}
                    Stored::Id(seen) => assert_eq!(seen, id),
                    other => panic!("a reader saw {other:?}"),
                }
            }
            let leftovers: Vec<_> = std::fs::read_dir(home.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .filter(|name| name != HOST_ID_FILE)
                .collect();
            assert!(leftovers.is_empty(), "staged files remain: {leftovers:?}");
        }
    }

    /// HS2-XDCDC9: an empty `host-id` (an older build mid-write) is waited out; one that stays
    /// empty reads as no host and is left as it is.
    #[test]
    fn hs2_xdcdc9_an_empty_host_id_is_waited_out_then_read_as_none() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(HOST_ID_FILE);
        std::fs::write(&path, "").unwrap();
        let writer = {
            let path = path.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(40));
                std::fs::write(&path, "01SYNTHETICHOSTID000000000").unwrap();
            })
        };
        assert_eq!(
            host_id_in(home.path()).as_deref(),
            Some("01SYNTHETICHOSTID000000000")
        );
        writer.join().unwrap();
        let stays_empty = tempfile::tempdir().unwrap();
        std::fs::write(stays_empty.path().join(HOST_ID_FILE), "").unwrap();
        assert_eq!(host_id_in(stays_empty.path()), None);
        assert_eq!(
            std::fs::read_to_string(stays_empty.path().join(HOST_ID_FILE)).unwrap(),
            ""
        );
    }

    #[test]
    fn hs2_dqjpw0_origin_is_local_remote_or_unknown() {
        let local = Some("HOSTA");
        assert_eq!(origin(None, Some("HOSTA"), local), None, "no live claim");
        assert_eq!(
            origin(Some("w"), None, local),
            None,
            "legacy claim: unknown"
        );
        assert_eq!(
            origin(Some("w"), Some("HOSTA"), local),
            Some(ClaimOrigin::Local)
        );
        assert_eq!(
            origin(Some("w"), Some("HOSTB"), local),
            Some(ClaimOrigin::Remote)
        );
        // A reader that cannot know its own host sees every recorded host as remote.
        assert_eq!(
            origin(Some("w"), Some("HOSTA"), None),
            Some(ClaimOrigin::Remote)
        );
    }
}
