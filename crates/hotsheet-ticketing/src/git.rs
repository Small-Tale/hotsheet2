//! The single constructor for every `git` subprocess Hot Sheet spawns (HS2-RRD417).
//!
//! Git locates its repository from inherited environment variables before it looks at
//! the working directory or `-C`: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`,
//! `GIT_OBJECT_DIRECTORY`, `GIT_COMMON_DIR`, and friends. Git hooks, `git rebase
//! --exec`, `git bisect run`, merge drivers, and many wrapper tools export them. A Hot
//! Sheet process started under one of them would otherwise commit tickets into the
//! *calling* repository, or turn it bare with `git init --bare <path>`.
//!
//! [`command`] returns a [`Command`] for `git` with every repository-locating variable
//! removed, so the store path Hot Sheet passes (`-C <store>` or
//! [`Command::current_dir`]) is the only thing that selects the repository.
//! [`command_in`] additionally pins both. A source-scan test forbids a bare
//! `Command::new("git")` anywhere else under `crates/`.
//!
//! Identity and configuration variables that do not pick a repository
//! (`GIT_AUTHOR_*`, `GIT_COMMITTER_*`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`,
//! `GIT_SSH_COMMAND`, `GIT_TERMINAL_PROMPT`, ...) are deliberately kept.
//!
//! [`command`] also sets `GIT_OPTIONAL_LOCKS=0` (HS2-NM6E27). Without it, a read such as
//! `git status` or `git diff` takes `index.lock` to refresh the index's stat cache, and a
//! commit that runs at the same moment in the same repository (the group registry
//! publisher, a ticket-store autocommit, or the user's own `git commit`) fails with
//! `Unable to create '.../index.lock': File exists`. Hot Sheet's reads of a code checkout
//! (repository status, the checkout watcher, code review) and of a store never need that
//! refresh; every write still takes Git's mandatory locks.
//!
//! [`command`] gives Git an empty stdin (HS2-GN4X0B). Hot Sheet never feeds Git through an
//! inherited stdin, and a caller that pipes data sets its own. On Windows a child that
//! inherits a pipe this process has a read pending on blocks during startup: Git for
//! Windows and its MSYS `sh` query their standard handles, and I/O on a synchronous pipe
//! is serialized. A server started with `--exit-on-stdin-eof` (and `hotsheet-mcp`, which
//! reads JSON-RPC from stdin) keeps such a read pending, so every `git diff --cached
//! --quiet` it ran with `.status()` hung and the store's sync never finished a cycle.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Environment variables removed from every git subprocess.
///
/// The first block is exactly what `git rev-parse --local-env-vars` prints: the set
/// git itself clears before it runs a command in a *different* repository (for
/// example a submodule). The second block adds variables that also change which
/// repository or refs a command sees: namespace selection, discovery limits, and the
/// receive-pack quarantine directory.
pub const REPOSITORY_ENV_VARS: &[&str] = &[
    // `git rev-parse --local-env-vars`
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_COMMON_DIR",
    // Additional repository/ref selection.
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    "GIT_QUARANTINE_PATH",
];

/// A `git` [`Command`] with every [`REPOSITORY_ENV_VARS`] entry removed.
///
/// The caller must still name the repository explicitly, with `-C <dir>`,
/// [`Command::current_dir`], or an absolute path argument (`git init <path>`).
/// Prefer [`command_in`] when one directory is the whole context.
#[must_use]
pub fn command() -> Command {
    // This is the one sanctioned bare git spawn; every other site goes through here.
    let mut cmd = Command::new("git");
    remove_repository_env(&mut cmd);
    // HS2-NM6E27: reads never take `index.lock` behind a concurrent commit's back.
    cmd.env(OPTIONAL_LOCKS_VAR, "0");
    // HS2-GN4X0B: never hand Git this process's stdin (see the module docs).
    cmd.stdin(Stdio::null());
    cmd
}

/// The variable that stops Git's optional `index.lock` refresh in reads (HS2-NM6E27).
pub const OPTIONAL_LOCKS_VAR: &str = "GIT_OPTIONAL_LOCKS";

/// A [`Command`] for any non-git program Hot Sheet launches (an AI tool, a configured
/// command, the terminal broker, an external app), with every [`REPOSITORY_ENV_VARS`]
/// entry removed (HS2-J79CZF).
///
/// A process launched from a server or CLI that was itself started from a git hook or
/// `git bisect run` would otherwise run its own `git` against the hook's repository
/// instead of the checkout it was started in. Explicit `.env(...)` calls made after this
/// still apply. A source-scan test forbids a bare `Command::new` in the launching
/// crates' production code.
///
/// It also drops the local host's inherited `HOT_SHEET_*` build pins
/// (`HOT_SHEET_BUILD_REVISION`, `HOT_SHEET_LOCAL_SOURCE_ROOT`; HS2-CGVHTM), matching the
/// PTY `scrub_env` (HS2-6C7NQ7): a `cargo build` run by a launched process would
/// otherwise bake the pin in as an explicit release revision and disable
/// source-staleness detection. Those values are build-time inputs only (read through
/// `option_env!`), so no launched child needs them at run time. The `HOTSHEET_*`
/// launch markers are a different prefix and are kept.
#[must_use]
pub fn launch(program: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(program);
    remove_repository_env(&mut cmd);
    remove_build_pins(&mut cmd, std::env::vars_os().map(|(key, _)| key));
    cmd
}

/// HS2-H1EK8R, HS2-E5B0K0: the full path `program` names for a child that runs in `cwd`
/// with `search` as its `PATH`, as `execvp` would find it. An absolute path is kept. A
/// relative path with a directory part is joined to `cwd` (kept as given without one).
/// A bare name is the first executable regular file of that name on `search`, an empty
/// or relative entry counting from `cwd` (or this process's directory); `None` when no
/// entry holds one.
///
/// Why: the standard library starts a bare name under a changed `PATH`, or a relative
/// path under a changed working directory, with `fork` + `exec` instead of
/// `posix_spawn`. Hot Sheet's processes are multi-threaded, and on macOS a forked child
/// can abort in libSystem's fork handlers before `exec` when another thread was inside
/// a one-time initialization; the parent then sees the child killed (SIGKILL). A full
/// path is started with `posix_spawn`, which runs no handlers in a copy of this process.
/// Off Unix the program is returned as given.
#[must_use]
pub fn program_path(
    program: impl AsRef<OsStr>,
    search: Option<&OsStr>,
    cwd: Option<&Path>,
) -> Option<std::path::PathBuf> {
    let program = Path::new(program.as_ref());
    if cfg!(not(unix)) || program.is_absolute() {
        return Some(program.to_path_buf());
    }
    let base = cwd.map_or_else(|| Path::new(".").to_path_buf(), Path::to_path_buf);
    if program.components().count() > 1 {
        return Some(cwd.map_or_else(|| program.to_path_buf(), |cwd| cwd.join(program)));
    }
    std::env::split_paths(search?)
        .map(|entry| base.join(entry).join(program))
        .find(|candidate| is_executable_file(candidate))
}

#[cfg(unix)]
pub(crate) fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub(crate) fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// The `PATH` a child launched with `envs` applied sees: the last `PATH` among them, or
/// this process's own (HS2-E5B0K0).
#[must_use]
pub fn child_path<K, V>(envs: impl IntoIterator<Item = (K, V)>) -> Option<std::ffi::OsString>
where
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    envs.into_iter()
        .filter(|(key, _)| key.as_ref() == "PATH")
        .last()
        .map(|(_, value)| value.as_ref().to_owned())
        .or_else(|| std::env::var_os("PATH"))
}

/// [`launch`] for `program` resolved by [`program_path`] against the `PATH` (`search`)
/// and working directory (`cwd`) the child will have, so the standard library starts it
/// with `posix_spawn`, never by forking this multi-threaded process (HS2-E5B0K0). A name
/// found nowhere is kept as given, so its spawn fails with "not found" as before.
#[must_use]
pub fn launch_resolved(
    program: impl AsRef<OsStr>,
    search: Option<&OsStr>,
    cwd: Option<&Path>,
) -> Command {
    match program_path(program.as_ref(), search, cwd) {
        Some(path) => launch(path),
        None => launch(program),
    }
}

/// Prefix of the local host's build-pin variables removed from launched processes.
pub const BUILD_PIN_PREFIX: &str = "HOT_SHEET_";

/// Remove every variable in `inherited` whose name starts with [`BUILD_PIN_PREFIX`].
pub fn remove_build_pins<I, K>(cmd: &mut Command, inherited: I) -> &mut Command
where
    I: IntoIterator<Item = K>,
    K: AsRef<OsStr>,
{
    for key in inherited {
        let key = key.as_ref();
        if key
            .to_str()
            .is_some_and(|key| key.starts_with(BUILD_PIN_PREFIX))
        {
            cmd.env_remove(key);
        }
    }
    cmd
}

/// Remove every [`REPOSITORY_ENV_VARS`] entry from `cmd`'s environment.
pub fn remove_repository_env(cmd: &mut Command) -> &mut Command {
    for var in REPOSITORY_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd
}

/// HS2-NKD80S: the absolute Git directory of the work tree at `root`, from a
/// process-wide cache. Each store write asked Git for it, or for a path inside it, six
/// times; a work tree's Git directory does not change while its path does not, so it
/// is asked once per root. A cached directory that no longer exists is asked again.
/// `Ok(None)` when Git finds no repository at `root`.
pub fn absolute_git_dir(root: &Path) -> std::io::Result<Option<std::path::PathBuf>> {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};
    static KNOWN: OnceLock<Mutex<HashMap<PathBuf, PathBuf>>> = OnceLock::new();
    // One key per directory however it is spelled (`/var` and `/private/var` on macOS).
    let key = hotsheet_sync::paths::canonicalize(root).or_else(|_| std::path::absolute(root))?;
    let known = KNOWN.get_or_init(Default::default);
    if let Some(dir) = known
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
        .filter(|dir| dir.is_dir())
    {
        return Ok(Some(dir.clone()));
    }
    let out = command()
        .arg("-C")
        .arg(&key)
        .args(["rev-parse", "--absolute-git-dir"])
        .output()?;
    if !out.status.success() {
        return Ok(None);
    }
    // HS2-ECJ188: Git for Windows prints `C:/...`; keep the native spelling.
    let dir = hotsheet_sync::paths::from_git(
        String::from_utf8_lossy(&out.stdout).trim_end_matches(['\n', '\r']),
    );
    known
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, dir.clone());
    Ok(Some(dir))
}

/// [`command`] run in `dir`: sets both the working directory and `-C <dir>`.
///
/// A relative `dir` is made absolute first, so `-C` cannot resolve it a second time
/// against the new working directory. A Windows verbatim directory (`\\?\C:\...`) is
/// passed in its ordinary spelling, which Git for Windows accepts (HS2-ECJ188).
#[must_use]
pub fn command_in(dir: impl AsRef<Path>) -> Command {
    let dir = std::path::absolute(dir.as_ref()).unwrap_or_else(|_| dir.as_ref().to_owned());
    let dir = hotsheet_sync::paths::simplified(&dir);
    let dir = dir.as_ref();
    let mut cmd = command();
    cmd.current_dir(dir).arg("-C").arg(dir);
    cmd
}

/// HS2-556ABR: resolve the shared directory for managed ancestry checks. Git's
/// replacement-object flag leaves on-disk grafts and shallow boundaries in effect.
pub(crate) fn managed_history_directory(repository: &Path) -> Option<PathBuf> {
    let output = command_in(repository)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = std::str::from_utf8(&output.stdout)
        .ok()?
        .strip_suffix('\n')?;
    #[cfg(windows)]
    let path = path.strip_suffix('\r').unwrap_or(path);
    let directory = hotsheet_sync::paths::from_git(path);
    (directory.is_absolute() && has_complete_managed_history(&directory)).then_some(directory)
}

pub(crate) fn has_complete_managed_history(directory: &Path) -> bool {
    directory.is_dir()
        && ["info/grafts", "shallow"].iter().all(|entry| {
            matches!(std::fs::symlink_metadata(directory.join(entry)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    /// HS2-M269HC: test processes read the repository's synthetic global Git config, so
    /// no detached auto-maintenance outlives a test and no developer setting leaks in.
    #[test]
    fn hs2_m269hc_tests_use_the_repository_global_git_config() {
        let global = std::env::var_os("GIT_CONFIG_GLOBAL").map(PathBuf::from);
        assert!(
            global
                .as_deref()
                .is_some_and(|path| path.ends_with(".cargo/test-gitconfig")),
            "{global:?}"
        );
        let get = |key: &str| {
            let out = command()
                .args(["config", "--global", "--get", key])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        assert_eq!(get("maintenance.auto"), "false");
        // HS2-726EXJ: one initial branch on every git version, matching CI.
        assert_eq!(get("init.defaultBranch"), "master");
        assert_eq!(get("user.email"), "test@example.invalid");
    }

    /// The environment variable that makes [`hs2_gn4x0b_git_never_inherits_stdin`] run its
    /// child half: spawn Git with this process's stdin left at its default.
    const STDIN_CHILD: &str = "HOTSHEET_TEST_GIT_STDIN_CHILD";

    /// HS2-GN4X0B: a Git child started with the default `spawn`/`status` stdio reads an empty
    /// stdin, never the caller's. The test re-runs itself with a stdin pipe that holds data;
    /// the child half runs an alias that copies its stdin, which must come back empty.
    #[test]
    fn hs2_gn4x0b_git_never_inherits_stdin() {
        if std::env::var_os(STDIN_CHILD).is_some() {
            let copied = command()
                .args(["-c", "alias.copy-stdin=!cat", "copy-stdin"])
                .stdout(Stdio::piped())
                .spawn()
                .and_then(std::process::Child::wait_with_output)
                .unwrap();
            assert!(copied.status.success(), "{copied:?}");
            print!("copied=[{}]", String::from_utf8_lossy(&copied.stdout));
            return;
        }
        use std::io::Write;
        let mut runner = Command::new(std::env::current_exe().unwrap())
            .args([
                "git::tests::hs2_gn4x0b_git_never_inherits_stdin",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(STDIN_CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        runner
            .stdin
            .take()
            .unwrap()
            .write_all(b"inherited-bytes")
            .unwrap();
        let output = runner.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("copied=[]"), "{stdout}");
    }

    /// HS2-NKD80S: the Git directory is answered from the cache once known, a
    /// directory that went away is asked again, and a path outside any repository is
    /// `None`.
    #[test]
    fn hs2_nkd80s_the_git_directory_is_cached_per_root_and_asked_again_when_gone() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        assert!(
            command_in(&repo)
                .arg("init")
                .arg("-q")
                .status()
                .unwrap()
                .success()
        );
        let first = absolute_git_dir(&repo).unwrap().unwrap();
        assert_eq!(
            first,
            hotsheet_sync::paths::canonicalize(repo.join(".git")).unwrap()
        );
        // The same directory spelled differently is the same answer.
        let spelled = repo.join(".").join("..").join("repo");
        assert_eq!(absolute_git_dir(&spelled).unwrap().unwrap(), first);
        // Gone, then a new repository at the same path: asked again.
        std::fs::remove_dir_all(repo.join(".git")).unwrap();
        assert!(
            command_in(&repo)
                .arg("init")
                .arg("-q")
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(absolute_git_dir(&repo).unwrap().unwrap(), first);
        let outside = root.path().join("plain");
        std::fs::create_dir(&outside).unwrap();
        assert_eq!(absolute_git_dir(&outside).unwrap(), None);
    }

    #[test]
    fn covers_every_variable_git_clears_for_other_repositories() {
        let out = command()
            .args(["rev-parse", "--local-env-vars"])
            .output()
            .expect("git runs");
        assert!(out.status.success());
        let ours: BTreeSet<&str> = REPOSITORY_ENV_VARS.iter().copied().collect();
        let missing: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|v| !v.is_empty() && !ours.contains(v))
            .map(str::to_owned)
            .collect();
        assert!(
            missing.is_empty(),
            "this git clears {missing:?} for other repositories; add them to REPOSITORY_ENV_VARS"
        );
    }

    #[test]
    fn command_removes_repository_variables_and_keeps_identity() {
        let mut cmd = command();
        cmd.env("GIT_AUTHOR_NAME", "kept");
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        for var in REPOSITORY_ENV_VARS {
            assert!(
                envs.iter().any(|(k, v)| k == var && v.is_none()),
                "{var} must be removed"
            );
        }
        assert!(
            envs.iter()
                .any(|(k, v)| k == "GIT_AUTHOR_NAME" && v.as_deref() == Some("kept"))
        );
    }

    /// HS2-CGVHTM: a launched child never sees the host's `HOT_SHEET_*` build pins, while
    /// `HOTSHEET_*` launch markers and ordinary variables survive.
    #[cfg(unix)]
    #[test]
    fn launched_child_does_not_inherit_build_pins() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "env"])
            .env("HOT_SHEET_BUILD_REVISION", "source-sha256:pinned")
            .env("HOT_SHEET_LOCAL_SOURCE_ROOT", "/pinned/root")
            .env("HOTSHEET_WORKER_ID", "w1")
            .env("KEEP_ME", "1");
        remove_build_pins(
            &mut cmd,
            [
                "HOT_SHEET_BUILD_REVISION",
                "HOT_SHEET_LOCAL_SOURCE_ROOT",
                "HOTSHEET_WORKER_ID",
                "KEEP_ME",
            ],
        );
        let out = cmd.output().expect("sh runs");
        let env = String::from_utf8_lossy(&out.stdout);
        assert!(!env.contains("HOT_SHEET_"), "{env}");
        assert!(env.contains("HOTSHEET_WORKER_ID=w1") && env.contains("KEEP_ME=1"));
    }

    /// `launch` removes exactly the inherited build pins plus the repository variables.
    #[test]
    fn launch_removes_inherited_build_pins_only() {
        let cmd = launch("claude");
        let removed: Vec<String> = cmd
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect();
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy().into_owned();
            if key.starts_with(BUILD_PIN_PREFIX) {
                assert!(removed.contains(&key), "{key} must be removed");
            }
        }
        assert!(
            removed.iter().all(|key| key.starts_with(BUILD_PIN_PREFIX)
                || REPOSITORY_ENV_VARS.contains(&key.as_str())),
            "{removed:?}"
        );
    }

    #[test]
    fn launch_removes_repository_variables_and_keeps_explicit_env() {
        let mut cmd = launch("claude");
        cmd.env("HOTSHEET_SERVER", "http://127.0.0.1:1")
            .env("GIT_SSH_COMMAND", "ssh");
        assert_eq!(cmd.get_program(), OsStr::new("claude"));
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        for var in REPOSITORY_ENV_VARS {
            assert!(
                envs.iter().any(|(k, v)| k == var && v.is_none()),
                "{var} must be removed from a launched process (HS2-J79CZF)"
            );
        }
        for (key, value) in [
            ("HOTSHEET_SERVER", "http://127.0.0.1:1"),
            ("GIT_SSH_COMMAND", "ssh"),
        ] {
            assert!(
                envs.iter()
                    .any(|(k, v)| k == key && v.as_deref() == Some(value))
            );
        }
    }

    /// HS2-NM6E27: every git subprocess runs without optional locks, so a Hot Sheet
    /// `git status` never holds `index.lock` while a commit in the same repository runs.
    #[test]
    fn hs2_nm6e27_command_disables_optional_index_locks() {
        let cmd = command();
        assert!(
            cmd.get_envs()
                .any(|(k, v)| k == OPTIONAL_LOCKS_VAR && v == Some(OsStr::new("0")))
        );
    }

    #[test]
    fn command_in_pins_working_directory_and_dash_c() {
        // An absolute path on every platform (`/some/store` is relative to a drive on Windows).
        let dir = std::env::temp_dir().join("some").join("store");
        let cmd = command_in(&dir);
        assert_eq!(cmd.get_current_dir(), Some(dir.as_path()));
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, vec![std::ffi::OsStr::new("-C"), dir.as_os_str()]);
    }

    /// HS2-ECJ188: Git never sees a verbatim directory on Windows; elsewhere a name
    /// that merely begins with `\\?\` is an ordinary relative file name and is kept.
    #[test]
    fn hs2_ecj188_command_in_never_passes_a_verbatim_directory_to_git() {
        let verbatim = PathBuf::from(r"\\?\C:\Users\runneradmin\store");
        let cmd = command_in(&verbatim);
        let args: Vec<_> = cmd.get_args().collect();
        if cfg!(windows) {
            let ordinary = Path::new(r"C:\Users\runneradmin\store");
            assert_eq!(cmd.get_current_dir(), Some(ordinary));
            assert_eq!(args[1], ordinary.as_os_str());
        } else {
            assert!(
                args[1]
                    .to_string_lossy()
                    .ends_with(r"\\?\C:\Users\runneradmin\store")
            );
        }
    }

    #[test]
    fn command_in_makes_a_relative_directory_absolute() {
        let cmd = command_in(Path::new("relative").join("store"));
        // Built from parts: Windows normalizes a `/` in an absolute path to `\`.
        let expected = std::env::current_dir()
            .unwrap()
            .join("relative")
            .join("store");
        assert_eq!(cmd.get_current_dir(), Some(expected.as_path()));
        assert_eq!(cmd.get_args().nth(1), Some(expected.as_os_str()));
    }

    /// HS2-E5B0K0: a program resolves as `execvp` would find it for the child's own
    /// `PATH` and working directory; absolute paths are kept, a relative path with a
    /// directory part counts from the working directory, a name found nowhere is `None`.
    #[cfg(unix)]
    #[test]
    fn hs2_e5b0k0_a_program_resolves_for_the_childs_path_and_directory() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        for dir in ["plain", "tools", "other", "bin"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        // Not executable, then a directory of that name: both passed over.
        std::fs::write(root.join("plain/step"), "#!/bin/sh\n").unwrap();
        std::fs::create_dir(root.join("other/step")).unwrap();
        let script = root.join("tools/step");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let search =
            std::env::join_paths([root.join("plain"), root.join("other"), "tools".into()]).unwrap();
        assert_eq!(
            program_path("step", Some(&search), Some(root)),
            Some(script.clone())
        );
        assert_eq!(program_path("missing", Some(&search), Some(root)), None);
        assert_eq!(program_path("step", None, Some(root)), None);
        assert_eq!(program_path(&script, None, None), Some(script.clone()));
        assert_eq!(
            program_path("bin/run", None, Some(root)),
            Some(root.join("bin/run"))
        );
        assert_eq!(
            program_path("bin/run", None, None),
            Some(PathBuf::from("bin/run"))
        );
        // A name found nowhere is launched as given, so its spawn still reports not found.
        assert_eq!(
            launch_resolved("missing", Some(&search), Some(root)).get_program(),
            "missing"
        );
        assert_eq!(
            launch_resolved("step", Some(&search), Some(root)).get_program(),
            script.as_os_str()
        );
    }

    /// HS2-E5B0K0: the child's `PATH` is the last one its launch sets, else this process's.
    #[test]
    fn hs2_e5b0k0_the_childs_path_is_the_last_one_set() {
        let set = [("PATH", "/a"), ("HOME", "/h"), ("PATH", "/b")];
        assert_eq!(child_path(set), Some("/b".into()));
        assert_eq!(child_path([("HOME", "/h")]), std::env::var_os("PATH"));
    }
}
