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

use std::io;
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

pub(crate) struct StoreAttributes {
    pub(crate) attributes: PathBuf,
    /// The repository-relative prefix of the store (empty for an owned store).
    pub(crate) prefix: String,
    /// The Git-admin directory of this specific checkout, even when rules are shared.
    pub(crate) worktree_git_dir: PathBuf,
}

impl StoreAttributes {
    fn line(&self, driver: &Driver) -> String {
        format!("{}{}", self.prefix, driver.line)
    }
}

/// The store's Git-resolved `info/attributes` path and repository-relative prefix.
/// Linked worktrees share this file (HS2-5XEKZ8). [`crate::line_endings`] uses it too.
pub(crate) fn info_attributes(store: &Path) -> Option<StoreAttributes> {
    let text = crate::git::stdout_at(
        store,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/attributes",
            "--show-prefix",
            "--absolute-git-dir",
        ],
    )?;
    let mut lines = text.lines();
    let attributes = hotsheet_sync::paths::from_git(lines.next()?.trim_end_matches('\r'));
    let prefix = lines.next()?.trim_end_matches('\r').to_string();
    let worktree_git_dir = hotsheet_sync::paths::from_git(lines.next()?.trim_end_matches('\r'));
    (attributes.is_absolute() && worktree_git_dir.is_absolute()).then_some(StoreAttributes {
        attributes,
        prefix,
        worktree_git_dir,
    })
}

fn has_attribute(layout: &StoreAttributes, driver: &Driver) -> bool {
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
    let Some(layout) = info_attributes(store) else {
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
    let Some(layout) = info_attributes(store) else {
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
        if !has_attribute(&layout, driver)
            && matches!(
                append_info_attribute(&layout.attributes, driver.comment, &layout.line(driver)),
                Ok(true)
            )
        {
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

/// Create one directory inside a Git admin directory (`info/`, a marker folder) without
/// creating its parents. The admin directory was resolved by an earlier `git rev-parse`;
/// a store removed since then must stay removed. Recreating the parents here wrote
/// `.git/info/attributes` back into a deleted store, which the store watcher then filled
/// with an empty `tickets/` folder (HS2-070XT5).
///
/// # Errors
///
/// `dir`'s parent no longer exists, or `dir` could not be created as a directory.
pub fn create_git_admin_dir(dir: &Path) -> io::Result<()> {
    match std::fs::create_dir(dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(()),
        Err(error) => Err(error),
    }
}

/// Edit a file Git reads while Hot Sheet may write it (`info/exclude`, `info/attributes`).
///
/// HS2-2JEWJE: an in-place `std::fs::write` truncates the live file before writing it, so
/// a concurrent `git status` read an empty or partial exclude file and died with "cannot
/// use .git/info/exclude as an exclude file". This reads the file and publishes a complete
/// sibling through [`hotsheet_sync::files::replace`] (HS2-13KK94), so a reader sees the
/// whole previous file or the whole new one. It takes no lock and leaves no lock file in
/// the Git directory; [`edit_git_admin_file_locked`] adds one.
///
/// `edit` receives the current text (empty when the file is missing) and returns the new
/// text, or `None` to leave the file unchanged. The file's directory must already exist;
/// callers create it with [`create_git_admin_dir`] so a removed Git directory stays removed
/// (HS2-070XT5). Returns whether the file was replaced.
///
/// # Errors
///
/// The file exists but is not readable UTF-8 text (it is then left unchanged), or the
/// replacement failed.
pub fn edit_git_admin_file(
    path: &Path,
    edit: impl FnOnce(&str) -> Option<String>,
) -> io::Result<bool> {
    // HS2-WYDE4Y: another refresh may be renaming a new copy over this file; Windows can
    // refuse the open for that instant.
    let text = match hotsheet_sync::files::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let Some(updated) = edit(&text) else {
        return Ok(false);
    };
    if updated == text {
        return Ok(false);
    }
    crate::store::write_file_atomically(path, updated.as_bytes())?;
    Ok(true)
}

/// [`edit_git_admin_file`] under `<file>.hotsheet.lock`, re-reading the file under the
/// lock, so concurrent registrations never lose each other's lines (HS2-5XEKZ8).
///
/// # Errors
///
/// The lock could not be taken, or [`edit_git_admin_file`] failed.
pub(crate) fn edit_git_admin_file_locked(
    path: &Path,
    edit: impl FnOnce(&str) -> Option<String>,
) -> io::Result<bool> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path.with_extension("hotsheet.lock"))?;
    let _lock = crate::FileLock::acquire(lock)?;
    edit_git_admin_file(path, edit)
}

/// Add a local rule if absent, preserving concurrent registrations at the common path.
/// The lock is only held during the read and atomic replacement of the attributes file.
pub(crate) fn append_info_attribute(
    attributes: &Path,
    comment: &str,
    line: &str,
) -> io::Result<bool> {
    if let Some(dir) = attributes.parent() {
        create_git_admin_dir(dir)?;
    }
    edit_git_admin_file_locked(attributes, |text| {
        if text.lines().any(|existing| existing.trim() == line) {
            return None;
        }
        let mut text = text.to_owned();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(comment);
        text.push('\n');
        text.push_str(line);
        text.push('\n');
        Some(text)
    })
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
        // HS2-2SQ2GG: registration inspects this path without running the file.
        std::fs::write(&program, b"synthetic merge driver fixture\n").unwrap();
        program
    }

    /// HS2-070XT5: the server resolved a store's attributes path, a browser fixture then
    /// removed the store, and registration wrote `.git/info/attributes` back, recreating
    /// the deleted directory. A registration that outlives its store now fails and
    /// leaves the path absent; an existing admin directory still accepts the write.
    #[test]
    fn hs2_070xt5_registration_never_recreates_a_removed_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        std::fs::create_dir(&store).unwrap();
        assert!(git(&store, &["init", "--quiet"]));
        let layout = info_attributes(&store).unwrap();
        let marker_dir = layout.worktree_git_dir.join("hotsheet-line-endings-v1");
        let moved = dir.path().join("moved");
        std::fs::rename(&store, &moved).unwrap();

        let line = layout.line(&DRIVERS[0]);
        assert!(append_info_attribute(&layout.attributes, DRIVERS[0].comment, &line).is_err());
        assert!(create_git_admin_dir(&marker_dir).is_err());
        assert!(!store.exists(), "a removed store must not be recreated");

        // The same calls succeed where the Git directory exists, and repeat idempotently.
        std::fs::rename(&moved, &store).unwrap();
        std::fs::remove_dir_all(store.join(".git/info")).unwrap();
        assert!(append_info_attribute(&layout.attributes, DRIVERS[0].comment, &line).unwrap());
        assert!(!append_info_attribute(&layout.attributes, DRIVERS[0].comment, &line).unwrap());
        create_git_admin_dir(&marker_dir).unwrap();
        create_git_admin_dir(&marker_dir).unwrap();
        assert!(marker_dir.is_dir());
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
    fn hs2_5xekz8_linked_store_uses_common_attributes_without_touching_private_rules() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("code");
        let linked = dir.path().join("linked checkout");
        std::fs::create_dir(&repo).unwrap();
        assert!(git(&repo, &["init", "--quiet"]));
        assert!(git(
            &repo,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "seed",
            ],
        ));
        assert!(git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                linked.to_str().unwrap(),
                "HEAD",
            ],
        ));
        let ordinary_store = repo.join("ordinary");
        let linked_store = linked.join("tracking");
        std::fs::create_dir(&ordinary_store).unwrap();
        std::fs::create_dir(&linked_store).unwrap();

        let common = repo.join(".git/info/attributes");
        let private_git_dir = crate::git::stdout_at(&linked, &["rev-parse", "--absolute-git-dir"])
            .expect("linked Git directory");
        let private_attributes =
            hotsheet_sync::paths::from_git(private_git_dir.trim_end()).join("info/attributes");
        std::fs::create_dir_all(private_attributes.parent().unwrap()).unwrap();
        let private_rules = "private.txt diff=private-rule\n";
        std::fs::write(&private_attributes, private_rules).unwrap();
        std::fs::write(&common, "user.txt diff=user-rule\n").unwrap();

        let program = fake_program(dir.path());
        assert_eq!(
            ensure_registered(&ordinary_store, Some(&program)),
            MergeDriverStatus::Repaired
        );
        assert_eq!(
            ensure_registered(&linked_store, Some(&program)),
            MergeDriverStatus::Repaired
        );
        assert!(crate::line_endings::ensure_pinned(&linked_store).applies());
        let actual = crate::git::stdout_at(
            &linked,
            &[
                "check-attr",
                "merge",
                "text",
                "--",
                "tracking/tickets/sample.md",
                "tracking/people.json",
                "ordinary/tickets/sample.md",
                "outside/tickets/sample.md",
            ],
        )
        .unwrap();
        assert_eq!(
            actual.lines().collect::<Vec<_>>(),
            [
                "tracking/tickets/sample.md: merge: hotsheet-ticket",
                "tracking/tickets/sample.md: text: unset",
                "tracking/people.json: merge: hotsheet-roster",
                "tracking/people.json: text: unset",
                "ordinary/tickets/sample.md: merge: hotsheet-ticket",
                "ordinary/tickets/sample.md: text: unspecified",
                "outside/tickets/sample.md: merge: unspecified",
                "outside/tickets/sample.md: text: unspecified",
            ]
        );
        let contents = std::fs::read_to_string(&common).unwrap();
        assert!(contents.starts_with("user.txt diff=user-rule\n"));
        assert_eq!(
            ensure_registered(&linked_store, Some(&program)),
            MergeDriverStatus::Registered
        );
        assert_eq!(
            crate::line_endings::ensure_pinned(&linked_store),
            crate::line_endings::LineEndingStatus::Pinned
        );
        assert_eq!(std::fs::read_to_string(common).unwrap(), contents);
        assert_eq!(
            std::fs::read_to_string(private_attributes).unwrap(),
            private_rules
        );
    }

    #[test]
    fn hs2_5xekz8_concurrent_attribute_registration_keeps_every_prefix_once() {
        let dir = tempfile::tempdir().unwrap();
        let attributes = dir.path().join("attributes");
        let user_rule = "user.txt diff=user-rule";
        std::fs::write(&attributes, user_rule).unwrap();
        let prefixes = ["a", "b", "c", "d", "e", "f"];
        let start = std::sync::Barrier::new(prefixes.len());
        std::thread::scope(|scope| {
            for prefix in prefixes {
                let attributes = &attributes;
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    let line = format!("{prefix}/** -text");
                    assert!(append_info_attribute(attributes, "# fixture", &line).unwrap());
                    // Each thread also attempts a common rule. The locked recheck
                    // must leave one copy regardless of which thread added it.
                    append_info_attribute(attributes, "# fixture", "common/** -text").unwrap();
                });
            }
        });
        let content = std::fs::read_to_string(attributes).unwrap();
        assert_eq!(content.lines().next(), Some(user_rule));
        for prefix in prefixes.into_iter().chain(["common"]) {
            let line = format!("{prefix}/** -text");
            assert_eq!(
                content.lines().filter(|existing| *existing == line).count(),
                1
            );
        }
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
