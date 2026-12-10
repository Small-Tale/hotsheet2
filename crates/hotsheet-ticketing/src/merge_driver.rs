//! Local registration of the semantic ticket merge driver (HS2-18, HS2-9TV6A2, `docs/02`
//! §2.7).
//!
//! Git consults a merge driver only when an attribute names it and the repository's config
//! defines its command. The committed `.gitattributes` line is not enough: a rebase or a
//! `git merge-tree` replay reads attributes from the tree being merged, and an upstream
//! without that file leaves every replayed ticket to Git's text merge. So each checkout of
//! a store also carries the attribute in `<git-dir>/info/attributes`, which Git always
//! reads, and the driver command in its local config. Neither is ever committed, so every
//! machine that shares the remote registers them for itself; [`ensure_registered`] runs
//! before every sync integration and when a store is created, linked, opened by the
//! server, or checked by `doctor`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// The merge driver's name in Git config and attributes.
pub const DRIVER_NAME: &str = "hotsheet-ticket";

/// The attribute line, relative to the store root.
pub const ATTRIBUTE_LINE: &str = "tickets/**/*.md merge=hotsheet-ticket";

/// HS2-WWH6Q3: the roster merge driver's name in Git config and attributes.
pub const ROSTER_DRIVER_NAME: &str = "hotsheet-roster";

/// HS2-WWH6Q3: the roster's attribute line, relative to the store root.
pub const ROSTER_ATTRIBUTE_LINE: &str = "people.json merge=hotsheet-roster";

/// One semantic merge driver a store registers.
struct Driver {
    name: &'static str,
    label: &'static str,
    line: &'static str,
    comment: &'static str,
    command: fn(&Path) -> String,
}

/// Every semantic driver, tickets first. A store registered before a driver existed gets
/// it at the next [`ensure_registered`] (every sync, store open, `doctor`).
const DRIVERS: [Driver; 2] = [
    Driver {
        name: DRIVER_NAME,
        label: "Hot Sheet semantic ticket merge",
        line: ATTRIBUTE_LINE,
        comment: "# Hot Sheet semantic ticket merge (HS2-9TV6A2)",
        command: driver_command,
    },
    Driver {
        name: ROSTER_DRIVER_NAME,
        label: "Hot Sheet people roster merge",
        line: ROSTER_ATTRIBUTE_LINE,
        comment: "# Hot Sheet people roster merge (HS2-WWH6Q3)",
        command: roster_driver_command,
    },
];

/// HS2-WWH6Q3: the roster driver's Git config value for `program`.
#[must_use]
pub fn roster_driver_command(program: &Path) -> String {
    format!("\"{}\" merge-driver --roster %O %A %B", program.display())
}

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Record the `hotsheet-cli` executable that implements `merge-driver`. The CLI and the
/// server set it once at startup; the first value wins.
pub fn set_program(program: PathBuf) {
    let _ = PROGRAM.set(program);
}

#[cfg(test)]
thread_local! {
    /// A per-test driver program, so sync tests on one thread use a fake driver.
    pub(crate) static TEST_PROGRAM: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// The `hotsheet-cli` executable this process registers, if one was set.
#[must_use]
pub fn program() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(program) = TEST_PROGRAM.with(|program| program.borrow().clone()) {
        return Some(program);
    }
    PROGRAM.get().cloned()
}

/// The Git config value for `program`: Git appends nothing, so the placeholders name the
/// ancestor, ours (also the output), and theirs.
#[must_use]
pub fn driver_command(program: &Path) -> String {
    format!("\"{}\" merge-driver %O %A %B", program.display())
}

/// Whether the driver applies in a store, as found or after [`ensure_registered`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeDriverStatus {
    /// The attribute and a runnable driver command were already present.
    Registered,
    /// This call added the attribute or (re)wrote the driver command.
    Repaired,
    /// The semantic driver needs registration or repair.
    Missing,
}

impl MergeDriverStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Repaired => "repaired",
            Self::Missing => "missing",
        }
    }

    /// Whether ticket merges go through the driver.
    #[must_use]
    pub fn applies(self) -> bool {
        self != Self::Missing
    }
}

struct Layout {
    attributes: PathBuf,
    /// The repository-relative prefix of the store (empty for an owned store).
    prefix: String,
}

impl Layout {
    fn line(&self, driver: &Driver) -> String {
        format!("{}{}", self.prefix, driver.line)
    }
}

/// The store's `info/attributes` path and the store's prefix within its repository (empty
/// for an owned store; `tickets/` lives under it for a designated root). Shared with
/// [`crate::line_endings`], which pins the store's line endings in the same file.
pub(crate) fn info_attributes(store: &Path) -> Option<(PathBuf, String)> {
    let text = crate::git::stdout_at(store, &["rev-parse", "--absolute-git-dir", "--show-prefix"])?;
    let mut lines = text.lines();
    let git_dir = PathBuf::from(lines.next()?.trim_end_matches('\r'));
    let prefix = lines
        .next()
        .unwrap_or("")
        .trim_end_matches('\r')
        .to_string();
    Some((git_dir.join("info").join("attributes"), prefix))
}

/// The store's `info/attributes` path and the attribute line relative to the repository
/// root (a designated root's tickets live under its prefix).
fn layout(store: &Path) -> Option<Layout> {
    let (attributes, prefix) = info_attributes(store)?;
    Some(Layout { attributes, prefix })
}

fn has_attribute(layout: &Layout, driver: &Driver) -> bool {
    let wanted = layout.line(driver);
    std::fs::read_to_string(&layout.attributes)
        .is_ok_and(|text| text.lines().any(|line| line.trim() == wanted))
}

fn configured(store: &Path, driver: &Driver) -> bool {
    configured_command(store, driver.name).is_some_and(|command| runnable(&command))
}

#[cfg(test)]
fn configured_driver(store: &Path) -> Option<String> {
    configured_command(store, DRIVER_NAME)
}

fn configured_command(store: &Path, name: &str) -> Option<String> {
    let key = format!("merge.{name}.driver");
    let value = crate::git::stdout_at(store, &["config", "--get", &key])?
        .trim()
        .to_string();
    (!value.is_empty()).then_some(value)
}

/// Check the configured program by name and path. Resolve bare names at merge time.
fn runnable(command: &str) -> bool {
    let command = command.trim_start();
    let program = command
        .chars()
        .next()
        .filter(|quote| matches!(*quote, '"' | '\''))
        .and_then(|quote| command.strip_prefix(quote)?.split_once(quote))
        .map(|(program, _)| program)
        .unwrap_or_else(|| command.split_whitespace().next().unwrap_or(""));
    if program.is_empty() {
        return false;
    }
    let path = Path::new(program);
    // HS2-TGPE3J: the separate migration tool rejects the merge-driver invocation.
    if path.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case("hotsheet-migrate")
            || name.eq_ignore_ascii_case("hotsheet-migrate.exe")
    }) {
        return false;
    }
    !path.is_absolute() || path.is_file()
}

/// The drivers' status without changing anything: registered only when every semantic
/// driver (tickets and, HS2-WWH6Q3, the people roster) has its attribute and a runnable
/// command.
#[must_use]
pub fn status(store: &Path) -> MergeDriverStatus {
    let Some(layout) = layout(store) else {
        return MergeDriverStatus::Missing;
    };
    if DRIVERS
        .iter()
        .all(|driver| configured(store, driver) && has_attribute(&layout, driver))
    {
        MergeDriverStatus::Registered
    } else {
        MergeDriverStatus::Missing
    }
}

/// Register each driver's local attribute in `info/attributes` and replace a missing,
/// vanished, or known unsupported driver command. `program` defaults to [`program`]. This
/// is idempotent and leaves the repository history alone. A store registered before a
/// driver existed (HS2-WWH6Q3's roster driver) gets it here.
pub fn ensure_registered(store: &Path, program_override: Option<&Path>) -> MergeDriverStatus {
    let Some(layout) = layout(store) else {
        return MergeDriverStatus::Missing;
    };
    let program = program_override.map(Path::to_path_buf).or_else(program);
    let mut repaired = false;
    let mut applies = true;
    for driver in &DRIVERS {
        let config_ok = configured(store, driver)
            || program.as_deref().is_some_and(|program| {
                let name_set =
                    git_config(store, &format!("merge.{}.name", driver.name), driver.label);
                let driver_set = git_config(
                    store,
                    &format!("merge.{}.driver", driver.name),
                    &(driver.command)(program),
                );
                repaired |= name_set && driver_set;
                name_set && driver_set
            });
        // The attribute is harmless without a driver command (Git then text-merges), so
        // it is written either way and the driver applies once a command is configured.
        if !has_attribute(&layout, driver) && append_attribute(&layout, driver) {
            repaired = true;
        }
        applies &= config_ok && has_attribute(&layout, driver);
    }
    match (applies, repaired) {
        (false, _) => MergeDriverStatus::Missing,
        (true, true) => MergeDriverStatus::Repaired,
        (true, false) => MergeDriverStatus::Registered,
    }
}

fn git_config(store: &Path, key: &str, value: &str) -> bool {
    crate::git::succeeds_at(store, &["config", key, value])
}

fn append_attribute(layout: &Layout, driver: &Driver) -> bool {
    if let Some(dir) = layout.attributes.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return false;
    }
    let mut text = std::fs::read_to_string(&layout.attributes).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(driver.comment);
    text.push('\n');
    text.push_str(&layout.line(driver));
    text.push('\n');
    crate::store::write_file_atomically(&layout.attributes, text.as_bytes()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> bool {
        crate::git::command()
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }

    fn fake_program(dir: &Path) -> PathBuf {
        let program = dir.join("fake-hotsheet-cli");
        std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
        program
    }

    #[test]
    fn hs2_9tv6a2_registers_the_attribute_and_driver_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        std::fs::create_dir(&store).unwrap();
        assert!(git(&store, &["init", "--quiet"]));
        let program = fake_program(dir.path());
        assert_eq!(status(&store), MergeDriverStatus::Missing);
        assert_eq!(
            ensure_registered(&store, Some(&program)),
            MergeDriverStatus::Repaired
        );
        assert_eq!(status(&store), MergeDriverStatus::Registered);
        assert_eq!(
            ensure_registered(&store, Some(&program)),
            MergeDriverStatus::Registered
        );
        let attributes = std::fs::read_to_string(store.join(".git/info/attributes")).unwrap();
        assert_eq!(
            attributes.matches(ATTRIBUTE_LINE).count(),
            1,
            "{attributes}"
        );
        assert_eq!(configured_driver(&store).unwrap(), driver_command(&program));
        // Nothing is committed or added to the working tree.
        assert!(!store.join(".gitattributes").exists());
    }

    /// HS2-WWH6Q3: a store registers the `people.json` roster driver beside the ticket
    /// driver, and a store registered before the roster driver existed (only the ticket
    /// attribute and command) reads as missing and gets it at the next registration,
    /// keeping its ticket command.
    #[test]
    fn hs2_wwh6q3_the_roster_driver_is_registered_and_added_on_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let program = fake_program(dir.path());
        let fresh = dir.path().join("fresh");
        std::fs::create_dir(&fresh).unwrap();
        assert!(git(&fresh, &["init", "--quiet"]));
        assert_eq!(
            ensure_registered(&fresh, Some(&program)),
            MergeDriverStatus::Repaired
        );
        let attributes = std::fs::read_to_string(fresh.join(".git/info/attributes")).unwrap();
        assert_eq!(
            attributes.matches(ROSTER_ATTRIBUTE_LINE).count(),
            1,
            "{attributes}"
        );
        assert_eq!(
            configured_command(&fresh, ROSTER_DRIVER_NAME).unwrap(),
            roster_driver_command(&program)
        );

        // An older store: only the ticket driver, as registrations before HS2-WWH6Q3 left it.
        let old = dir.path().join("old");
        std::fs::create_dir(&old).unwrap();
        assert!(git(&old, &["init", "--quiet"]));
        let older_program = fake_program(&old);
        assert!(git_config(
            &old,
            "merge.hotsheet-ticket.driver",
            &driver_command(&older_program)
        ));
        std::fs::create_dir_all(old.join(".git/info")).unwrap();
        std::fs::write(
            old.join(".git/info/attributes"),
            format!("# Hot Sheet semantic ticket merge (HS2-9TV6A2)\n{ATTRIBUTE_LINE}\n"),
        )
        .unwrap();
        assert_eq!(status(&old), MergeDriverStatus::Missing);
        assert_eq!(
            ensure_registered(&old, Some(&program)),
            MergeDriverStatus::Repaired
        );
        assert_eq!(status(&old), MergeDriverStatus::Registered);
        assert_eq!(
            configured_driver(&old).unwrap(),
            driver_command(&older_program),
            "a working ticket command is kept"
        );
        assert_eq!(
            configured_command(&old, ROSTER_DRIVER_NAME).unwrap(),
            roster_driver_command(&program)
        );
        let attributes = std::fs::read_to_string(old.join(".git/info/attributes")).unwrap();
        assert_eq!(
            attributes.matches(ATTRIBUTE_LINE).count(),
            1,
            "{attributes}"
        );
        assert_eq!(
            attributes.matches(ROSTER_ATTRIBUTE_LINE).count(),
            1,
            "{attributes}"
        );
        assert_eq!(
            ensure_registered(&old, Some(&program)),
            MergeDriverStatus::Registered
        );
    }

    #[test]
    fn hs2_9tv6a2_a_driver_whose_program_vanished_is_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        std::fs::create_dir(&store).unwrap();
        assert!(git(&store, &["init", "--quiet"]));
        let gone = dir.path().join("removed-install").join("hotsheet-cli");
        assert!(git_config(
            &store,
            "merge.hotsheet-ticket.driver",
            &driver_command(&gone)
        ));
        let program = fake_program(dir.path());
        assert_eq!(status(&store), MergeDriverStatus::Missing);
        assert_eq!(
            ensure_registered(&store, Some(&program)),
            MergeDriverStatus::Repaired
        );
        assert_eq!(configured_driver(&store).unwrap(), driver_command(&program));
        // A bare program name is left to PATH.
        assert!(runnable("hotsheet-cli merge-driver %O %A %B"));
        assert!(!runnable(""));
    }

    #[test]
    fn hs2_tgpe3j_recognizes_migrator_executable_and_preserves_custom_drivers() {
        let dir = tempfile::tempdir().unwrap();
        let tools = dir.path().join("installed tools");
        std::fs::create_dir(&tools).unwrap();
        for name in ["hotsheet-migrate", "hotsheet-migrate.EXE"] {
            let migrator = tools.join(name);
            std::fs::write(&migrator, "synthetic executable").unwrap();
            assert!(!runnable(&driver_command(&migrator)));
            assert!(!runnable(&format!(
                "'{}' merge-driver %O %A %B",
                migrator.display()
            )));
            assert!(!runnable(&format!("{name} merge-driver %O %A %B")));
        }

        let custom = fake_program(&tools);
        assert!(runnable(&driver_command(&custom)));
        assert!(runnable(&format!("'{}' %O %A %B", custom.display())));
        assert!(runnable(
            "custom-driver --adapter hotsheet-migrate %O %A %B"
        ));
    }

    #[test]
    fn hs2_9tv6a2_without_a_program_the_attribute_is_kept_and_status_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        std::fs::create_dir(&store).unwrap();
        assert!(git(&store, &["init", "--quiet"]));
        assert_eq!(ensure_registered(&store, None), MergeDriverStatus::Missing);
        assert!(
            std::fs::read_to_string(store.join(".git/info/attributes"))
                .unwrap()
                .contains(ATTRIBUTE_LINE)
        );
        assert_eq!(
            ensure_registered(&store, Some(&fake_program(dir.path()))),
            MergeDriverStatus::Repaired
        );
    }

    #[test]
    fn hs2_9tv6a2_a_designated_root_registers_its_prefixed_tickets() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("code");
        let store = repo.join("tracking");
        std::fs::create_dir_all(&store).unwrap();
        assert!(git(&repo, &["init", "--quiet"]));
        let program = fake_program(dir.path());
        assert_eq!(
            ensure_registered(&store, Some(&program)),
            MergeDriverStatus::Repaired
        );
        let attributes = std::fs::read_to_string(repo.join(".git/info/attributes")).unwrap();
        assert!(
            attributes.contains("tracking/tickets/**/*.md merge=hotsheet-ticket"),
            "{attributes}"
        );
        assert_eq!(status(&store), MergeDriverStatus::Registered);
    }

    #[test]
    fn hs2_9tv6a2_outside_a_repository_nothing_is_registered() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            ensure_registered(dir.path(), Some(&fake_program(dir.path()))),
            MergeDriverStatus::Missing
        );
    }
}
