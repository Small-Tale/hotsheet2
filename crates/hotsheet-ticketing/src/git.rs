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
//! [`run`] (with [`run_with_stdin`], [`run_at`], [`succeeds_at`], [`stdout_at`] and
//! [`completed`]) is the one runner that executes such a command (HS2-BZD7Q4). It always captures Git's output,
//! never inheriting this process's stdout (JSON-RPC in `hotsheet-mcp`), and a failure is a
//! [`GitError`] that keeps the spawn's io error or the run's exit status, stdout and
//! stderr, so a caller that only wants a yes/no answer still loses nothing a caller that
//! reports the failure needs.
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
use std::process::{Child, Command, ExitStatus, Stdio};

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

/// What a finished `git` run printed, and how it exited (HS2-BZD7Q4).
#[derive(Debug, Clone)]
pub struct GitOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    /// Raw, untrimmed stderr: lock-contention and push-reject detection read it verbatim.
    pub stderr: Vec<u8>,
}

impl GitOutput {
    /// stdout as text, invalid UTF-8 replaced.
    #[must_use]
    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// stderr as text, invalid UTF-8 replaced.
    #[must_use]
    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Why a `git` run did not succeed, with nothing dropped (HS2-BZD7Q4): a spawn failure
/// keeps its [`std::io::Error`] (and so its kind), and a non-zero exit keeps the exit
/// status, stdout and stderr of the run.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// Git could not be started or waited on (not installed, bad directory, ...).
    #[error("could not run `git {args}`: {source}")]
    Spawn {
        args: String,
        #[source]
        source: std::io::Error,
    },
    /// Git ran and exited unsuccessfully.
    #[error("`git {args}` failed ({}): {}", output.status, String::from_utf8_lossy(&output.stderr).trim())]
    Exit { args: String, output: GitOutput },
}

impl GitError {
    /// The spawn failure's [`std::io::ErrorKind`]; `None` when Git ran.
    #[must_use]
    pub fn io_kind(&self) -> Option<std::io::ErrorKind> {
        match self {
            Self::Spawn { source, .. } => Some(source.kind()),
            Self::Exit { .. } => None,
        }
    }

    /// Git's exit code; `None` for a spawn failure or a run ended by a signal.
    #[must_use]
    pub fn exit_code(&self) -> Option<i32> {
        self.output().and_then(|output| output.status.code())
    }

    /// The failed run's output; `None` for a spawn failure.
    #[must_use]
    pub fn output(&self) -> Option<&GitOutput> {
        match self {
            Self::Spawn { .. } => None,
            Self::Exit { output, .. } => Some(output),
        }
    }

    /// The failed run's output by value; `None` for a spawn failure.
    #[must_use]
    pub fn into_output(self) -> Option<GitOutput> {
        match self {
            Self::Spawn { .. } => None,
            Self::Exit { output, .. } => Some(output),
        }
    }

    /// The failed run's stderr, untrimmed; empty for a spawn failure.
    #[must_use]
    pub fn stderr(&self) -> String {
        self.output()
            .map(GitOutput::stderr_lossy)
            .unwrap_or_default()
    }
}

/// The arguments of `command` for messages, without a leading `-C <dir>`.
fn describe(command: &Command) -> String {
    let mut args: Vec<_> = command.get_args().collect();
    if args.first().is_some_and(|arg| *arg == "-C") {
        args.drain(..args.len().min(2));
    }
    args.iter()
        .map(|arg| arg.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Run a prepared git `command` (from [`command`] or [`command_in`]) to completion,
/// capturing stdout and stderr through the shared Git execution boundary
/// (HS2-BZD7Q4). The command's own environment, directory and stdin are left as built,
/// so every runner keeps its settings; output is always captured, never inherited.
pub fn run(command: &mut Command) -> Result<GitOutput, GitError> {
    let result = command.output();
    finish(command, result)
}

/// Start a prepared Git child whose pipes and exit are managed by the caller.
/// Preserves the command's stdio and the original spawn error.
pub(crate) fn spawn(command: &mut Command) -> std::io::Result<Child> {
    command.spawn()
}

/// [`run`] that writes `input` to Git's stdin first. A write error is ignored, as Git
/// reports a short read itself; the exit status decides the result.
pub fn run_with_stdin(command: &mut Command, input: &[u8]) -> Result<GitOutput, GitError> {
    use std::io::Write;
    let child = spawn(
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let result = child.and_then(|mut child| {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input);
        }
        child.wait_with_output()
    });
    finish(command, result)
}

fn finish(
    command: &Command,
    result: std::io::Result<std::process::Output>,
) -> Result<GitOutput, GitError> {
    match result {
        Err(source) => Err(GitError::Spawn {
            args: describe(command),
            source,
        }),
        Ok(output) => {
            let output = GitOutput {
                status: output.status,
                stdout: output.stdout,
                stderr: output.stderr,
            };
            if output.status.success() {
                Ok(output)
            } else {
                Err(GitError::Exit {
                    args: describe(command),
                    output,
                })
            }
        }
    }
}

/// [`run`] for `git -C root <args>` built on [`command`] (no working-directory change).
pub fn run_at(root: &Path, args: &[&str]) -> Result<GitOutput, GitError> {
    run(command().arg("-C").arg(root).args(args))
}

/// Whether `git -C root <args>` exits 0, for predicates such as `diff --quiet` where the
/// exit status is the answer. Not `#[must_use]`: some callers run a best-effort step
/// (`rebase --abort`) whose failure the next step reports.
pub fn succeeds_at(root: &Path, args: &[&str]) -> bool {
    run_at(root, args).is_ok()
}

/// stdout of `git -C root <args>` when it exits 0.
#[must_use]
pub fn stdout_at(root: &Path, args: &[&str]) -> Option<String> {
    run_at(root, args).ok().map(|output| output.stdout_lossy())
}

/// A [`run`] or [`run_with_stdin`] result with a non-zero exit turned back into its
/// output, for a caller that reads the exit status itself: `symbolic-ref --quiet` and
/// `check-ignore` answer with exit 1, a probe classifies a failure from its stderr, and
/// a version probe reads stdout whatever the status (HS2-6T6J82). Only a spawn failure
/// stays an error, as the [`std::io::Error`] `Command::output` would have returned.
pub fn completed(result: Result<GitOutput, GitError>) -> std::io::Result<GitOutput> {
    match result {
        Ok(output) | Err(GitError::Exit { output, .. }) => Ok(output),
        Err(GitError::Spawn { source, .. }) => Err(source),
    }
}

/// HS2-556ABR: resolve the shared directory for managed ancestry checks. Git's
/// replacement-object flag leaves on-disk grafts and shallow boundaries in effect.
pub(crate) fn managed_history_directory(repository: &Path) -> Option<PathBuf> {
    let output = run(command_in(repository).args([
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
    ]))
    .ok()?;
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

    /// HS2-BZD7Q4: a non-zero exit keeps its code, stdout and untrimmed stderr, and its
    /// message names the arguments without the `-C` directory.
    #[test]
    fn hs2_bzd7q4_a_failed_run_keeps_exit_code_stdout_and_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let error = run_at(
            dir.path(),
            &["-c", "alias.fail=!echo out; echo err >&2; exit 3", "fail"],
        )
        .unwrap_err();
        assert_eq!(error.exit_code(), Some(3));
        assert_eq!(error.io_kind(), None);
        assert_eq!(error.stderr(), "err\n");
        let output = error.output().unwrap();
        assert_eq!(output.stdout_lossy(), "out\n");
        assert!(!output.status.success());
        let message = error.to_string();
        assert!(message.starts_with("`git -c alias.fail="), "{message}");
        assert!(message.ends_with(": err"), "{message}");
        assert!(
            !message.contains(&dir.path().display().to_string()),
            "{message}"
        );
        assert_eq!(error.into_output().unwrap().stderr, b"err\n");
    }

    /// HS2-BZD7Q4: a Git that cannot start keeps its io error and kind, with no output.
    #[test]
    fn hs2_bzd7q4_a_spawn_failure_keeps_the_io_error_kind() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let error = run(command_in(&missing).arg("status")).unwrap_err();
        let GitError::Spawn { source, .. } = &error else {
            panic!("expected a spawn failure, got {error:?}");
        };
        if cfg!(unix) {
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        assert_eq!(error.io_kind(), Some(source.kind()));
        assert_eq!(error.exit_code(), None);
        assert!(error.output().is_none());
        assert_eq!(error.stderr(), "");
        assert!(
            error
                .to_string()
                .starts_with("could not run `git status`: "),
            "{error}"
        );
        assert!(std::error::Error::source(&error).is_some());
        assert!(error.into_output().is_none());
    }

    /// HS2-BZD7Q4: success keeps stdout and stderr; the predicates answer from the status.
    #[test]
    fn hs2_bzd7q4_success_keeps_output_and_the_predicates_follow_the_status() {
        let dir = tempfile::tempdir().unwrap();
        let output = run_at(
            dir.path(),
            &["-c", "alias.both=!echo out; echo warn >&2", "both"],
        )
        .unwrap();
        assert_eq!(output.stdout_lossy(), "out\n");
        assert_eq!(output.stderr_lossy(), "warn\n");
        assert!(succeeds_at(dir.path(), &["-c", "alias.t=!true", "t"]));
        assert!(!succeeds_at(dir.path(), &["-c", "alias.f=!false", "f"]));
        assert_eq!(
            stdout_at(dir.path(), &["-c", "alias.o=!echo hi", "o"]).as_deref(),
            Some("hi\n")
        );
        assert_eq!(
            stdout_at(dir.path(), &["-c", "alias.o=!echo hi; false", "o"]),
            None
        );
    }

    /// HS2-BZD7Q4: `run_with_stdin` feeds the input and keeps a failure's output.
    #[test]
    fn hs2_bzd7q4_run_with_stdin_feeds_input_and_keeps_failures() {
        let dir = tempfile::tempdir().unwrap();
        let copied = run_with_stdin(
            command()
                .arg("-C")
                .arg(dir.path())
                .args(["-c", "alias.copy=!cat", "copy"]),
            b"fed bytes",
        )
        .unwrap();
        assert_eq!(copied.stdout, b"fed bytes");
        let error = run_with_stdin(
            command().arg("-C").arg(dir.path()).args([
                "-c",
                "alias.reject=!cat >&2; exit 4",
                "reject",
            ]),
            b"rejected",
        )
        .unwrap_err();
        assert_eq!(error.exit_code(), Some(4));
        assert_eq!(error.stderr(), "rejected");
        let missing = dir.path().join("missing");
        let error = run_with_stdin(command_in(&missing).arg("status"), b"x").unwrap_err();
        assert!(error.io_kind().is_some(), "{error:?}");
    }

    /// HS2-6T6J82: `completed` hands back a non-zero exit's output and keeps only a spawn
    /// failure as an error, with the io error `Command::output` would have returned.
    #[test]
    fn hs2_6t6j82_completed_returns_any_exit_and_keeps_spawn_errors() {
        let dir = tempfile::tempdir().unwrap();
        let failed = completed(run_at(
            dir.path(),
            &["-c", "alias.one=!echo out; echo err >&2; exit 1", "one"],
        ))
        .unwrap();
        assert_eq!(failed.status.code(), Some(1));
        assert_eq!(failed.stdout_lossy(), "out\n");
        assert_eq!(failed.stderr_lossy(), "err\n");
        let passed = completed(run_at(dir.path(), &["-c", "alias.o=!echo hi", "o"])).unwrap();
        assert!(passed.status.success());
        assert_eq!(passed.stdout_lossy(), "hi\n");
        let missing = dir.path().join("missing");
        let direct = command_in(&missing).arg("status").output().unwrap_err();
        let error = completed(run(command_in(&missing).arg("status"))).unwrap_err();
        assert_eq!(error.kind(), direct.kind());
        assert_eq!(error.to_string(), direct.to_string());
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
