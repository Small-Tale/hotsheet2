//! The isolated `CODEX_HOME` a driven Codex runs in (HS2-YRDQNX, HS2-B7C66H). It moved out
//! of the host's launch safety into the first-party `ai-drive` crate (HS2-45SNE9); the host
//! reaches it only through the generic `ToolTransport::launch_home` hook.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub use hotsheet_sync::env_path::default_codex_home;

/// An MCP-free `CODEX_HOME` for a headless codex launch (HS2-YRDQNX). Codex reads
/// its MCP servers from `$CODEX_HOME/config.toml`, so `--mcp-config` can't isolate it the
/// way it isolates Claude; instead we hand codex a throwaway home whose ONLY `mcp_servers`
/// entry is the Hot Sheet shim — never the user's global servers (which may include an HS1
/// channel that could kill the dev instance). One-shot homes are cleaned on drop; durable
/// client/session homes retain thread metadata across server restarts.
pub struct IsolatedCodexHome {
    dir: CodexHomeDir,
    /// The tool program whose daemon runs against this home. `Some` for a daemon home —
    /// its daemon is stopped on drop so a run can't orphan it (HS2-9M6T68).
    daemon_program: Option<String>,
}

enum CodexHomeDir {
    Temporary(tempfile::TempDir),
    Persistent { _storage: PathBuf, runtime: PathBuf },
}

impl CodexHomeDir {
    fn path(&self) -> &Path {
        match self {
            Self::Temporary(dir) => dir.path(),
            Self::Persistent { runtime, .. } => runtime,
        }
    }
}

impl IsolatedCodexHome {
    /// Pin the MCP shim to the same machine home as the launched tool. Codex may
    /// sanitize the app-server environment before spawning MCP children (HS2-2KNVV0).
    pub fn set_mcp_hotsheet_home(
        &self,
        server_name: &str,
        home: &Path,
        actor_id: &str,
    ) -> Result<()> {
        let config_path = self.path().join("config.toml");
        let mut config: toml::Table = std::fs::read_to_string(&config_path)
            .with_context(|| format!("reading {}", config_path.display()))?
            .parse()
            .context("parsing isolated Codex config")?;
        let server = config
            .get_mut("mcp_servers")
            .and_then(toml::Value::as_table_mut)
            .and_then(|servers| servers.get_mut(server_name))
            .and_then(toml::Value::as_table_mut)
            .context("isolated Codex config is missing the Hot Sheet MCP server")?;
        let mut env = toml::Table::new();
        env.insert(
            "HOTSHEET_HOME".into(),
            toml::Value::String(home.to_string_lossy().into_owned()),
        );
        env.insert(
            "HOTSHEET_ACTOR_ROLE".into(),
            toml::Value::String("ai".into()),
        );
        env.insert(
            "HOTSHEET_ACTOR_ID".into(),
            toml::Value::String(actor_id.into()),
        );
        server.insert("env".into(), toml::Value::Table(env));
        std::fs::write(&config_path, toml::to_string_pretty(&config)?)
            .with_context(|| format!("writing {}", config_path.display()))
    }

    /// Let a driven Codex update its linked ticket store while keeping the rest of
    /// the machine under workspace-write. Git metadata needs its own root because
    /// Codex protects `.git` even when the surrounding store is writable.
    pub fn allow_linked_store_write(&self, store: &Path) -> Result<()> {
        let store = hotsheet_sync::paths::canonicalize(store)
            .with_context(|| format!("resolving linked store {}", store.display()))?;
        let output = hotsheet_ticketing::git::launch("git")
            .args(["rev-parse", "--absolute-git-dir", "--git-common-dir"])
            .current_dir(&store)
            .output()
            .context("locating linked store Git metadata")?;
        if !output.status.success() {
            anyhow::bail!(
                "locating linked store Git metadata failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        let git_paths =
            String::from_utf8(output.stdout).context("Git metadata paths are not UTF-8")?;
        let mut paths = git_paths.lines();
        let git_dir = paths.next().context("Git did not return its directory")?;
        let common_dir = paths
            .next()
            .context("Git did not return its common directory")?;
        let mut roots = vec![store.clone()];
        for path in [git_dir, common_dir] {
            let path = Path::new(path);
            let path = if path.is_absolute() {
                path.to_path_buf()
            } else {
                store.join(path)
            };
            roots.push(hotsheet_sync::paths::canonicalize(&path).with_context(|| {
                format!("resolving linked store Git metadata {}", path.display())
            })?);
        }
        roots.sort();
        roots.dedup();

        let config_path = self.path().join("config.toml");
        let mut config: toml::Table = std::fs::read_to_string(&config_path)
            .with_context(|| format!("reading {}", config_path.display()))?
            .parse()
            .context("parsing isolated Codex config")?;
        let mut sandbox = toml::Table::new();
        sandbox.insert(
            "writable_roots".into(),
            toml::Value::Array(
                roots
                    .iter()
                    .map(|path| toml::Value::String(path.to_string_lossy().into_owned()))
                    .collect(),
            ),
        );
        config.insert(
            "sandbox_workspace_write".into(),
            toml::Value::Table(sandbox),
        );
        std::fs::write(&config_path, toml::to_string_pretty(&config)?)
            .with_context(|| format!("writing {}", config_path.display()))?;
        Ok(())
    }

    /// Build the isolated home for a **direct** `app-server` (a fresh process per
    /// connection): copy `auth.json` from `source_home` (if present, so the launched codex
    /// stays signed in) and write a `config.toml` whose sole MCP server is `server_name` →
    /// `command`/`args`. No other user state is carried over.
    pub fn create(
        source_home: &Path,
        server_name: &str,
        command: &str,
        args: &[String],
    ) -> Result<Self> {
        Self::build(source_home, server_name, command, args, None)
    }

    /// Build the isolated home for the shared **daemon** (HS2-B7C66H): like [`create`], but
    /// under a **short** root (the daemon's control socket must fit `sun_path`, ~104 bytes
    /// on macOS — the default temp dir can overflow it) and with the managed standalone
    /// install symlinked in (the daemon needs `<home>/packages`). `program` is the tool
    /// whose daemon we start — recorded so it's stopped when this home drops (HS2-9M6T68).
    pub fn create_for_daemon(
        source_home: &Path,
        server_name: &str,
        command: &str,
        args: &[String],
        program: &str,
    ) -> Result<Self> {
        Self::build(source_home, server_name, command, args, Some(program))
    }

    /// Build the same isolated daemon home at a durable machine-local path. Used by
    /// client-owned conversations so Codex's thread metadata survives a server restart.
    pub fn create_persistent_for_daemon(
        path: &Path,
        source_home: &Path,
        server_name: &str,
        command: &str,
        args: &[String],
        program: Option<&str>,
    ) -> Result<Self> {
        std::fs::create_dir_all(path)
            .with_context(|| format!("creating persistent CODEX_HOME {}", path.display()))?;
        let runtime = persistent_runtime_path(path, program.is_some())?;
        Self::populate(
            CodexHomeDir::Persistent {
                _storage: path.to_path_buf(),
                runtime,
            },
            source_home,
            server_name,
            command,
            args,
            program,
        )
    }

    fn build(
        source_home: &Path,
        server_name: &str,
        command: &str,
        args: &[String],
        daemon_program: Option<&str>,
    ) -> Result<Self> {
        let for_daemon = daemon_program.is_some();
        let mut builder = tempfile::Builder::new();
        builder.prefix("hs2cx-");
        // For the daemon, keep the base short so `<home>/app-server-control/…sock` fits
        // sun_path; `/tmp` is short and writable on the unix targets `trigger` supports.
        let dir = if for_daemon && Path::new("/tmp").is_dir() {
            builder.tempdir_in("/tmp")
        } else {
            builder.tempdir()
        }
        .context("creating the isolated CODEX_HOME")?;

        Self::populate(
            CodexHomeDir::Temporary(dir),
            source_home,
            server_name,
            command,
            args,
            daemon_program,
        )
    }

    fn populate(
        dir: CodexHomeDir,
        source_home: &Path,
        server_name: &str,
        command: &str,
        args: &[String],
        daemon_program: Option<&str>,
    ) -> Result<Self> {
        let auth = source_home.join("auth.json");
        if auth.is_file() {
            std::fs::copy(&auth, dir.path().join("auth.json")).with_context(|| {
                format!("copying {} into the isolated CODEX_HOME", auth.display())
            })?;
        }
        std::fs::write(
            dir.path().join("config.toml"),
            isolated_codex_config(server_name, command, args),
        )
        .context("writing the isolated CODEX_HOME config.toml")?;

        if daemon_program.is_some() {
            // The daemon manages a standalone install under `<home>/packages`; symlink the
            // user's so it needn't re-download into the throwaway home.
            let src_pkgs = source_home.join("packages");
            if src_pkgs.exists() && !dir.path().join("packages").exists() {
                symlink_dir(&src_pkgs, &dir.path().join("packages")).with_context(|| {
                    format!(
                        "symlinking {} into the isolated CODEX_HOME",
                        src_pkgs.display()
                    )
                })?;
            }
        }
        Ok(Self {
            dir,
            daemon_program: daemon_program.map(str::to_string),
        })
    }

    /// The isolated home (set `CODEX_HOME` to this for the launched tool).
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

#[cfg(unix)]
fn persistent_runtime_path(storage: &Path, needs_short_socket_path: bool) -> Result<PathBuf> {
    use std::hash::{Hash, Hasher};
    if !needs_short_socket_path {
        return Ok(storage.to_path_buf());
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    storage.hash(&mut hasher);
    let state_root = storage
        .ancestors()
        .find(|candidate| candidate.file_name().is_some_and(|name| name == "drive"))
        .and_then(Path::parent)
        .or_else(|| storage.parent())
        .context("persistent CODEX_HOME has no state root")?;
    let runtime_root = state_root.join("d");
    std::fs::create_dir_all(&runtime_root).with_context(|| {
        format!(
            "creating short persistent CODEX_HOME root {}",
            runtime_root.display()
        )
    })?;
    let runtime = runtime_root.join(format!("{:016x}", hasher.finish()));
    if std::fs::symlink_metadata(storage).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        if !runtime.exists() {
            std::fs::create_dir(&runtime)
                .with_context(|| format!("creating CODEX_HOME {}", runtime.display()))?;
        }
        let actual = hotsheet_sync::paths::canonicalize(&runtime)?;
        let expected = hotsheet_sync::paths::canonicalize(storage)?;
        if actual != expected {
            anyhow::bail!(
                "persistent CODEX_HOME alias {} points to {} instead of {}",
                runtime.display(),
                actual.display(),
                expected.display()
            );
        }
    } else if runtime.exists() {
        let storage_empty = std::fs::read_dir(storage)
            .with_context(|| format!("reading persistent CODEX_HOME {}", storage.display()))?
            .next()
            .is_none();
        if !storage_empty {
            anyhow::bail!(
                "both persistent CODEX_HOME locations contain data: {} and {}",
                storage.display(),
                runtime.display()
            );
        }
        std::fs::remove_dir(storage)?;
        symlink_dir(&runtime, storage).with_context(|| {
            format!(
                "linking persistent CODEX_HOME {} to {}",
                storage.display(),
                runtime.display()
            )
        })?;
    } else {
        std::fs::rename(storage, &runtime).with_context(|| {
            format!(
                "moving persistent CODEX_HOME {} to short path {}",
                storage.display(),
                runtime.display()
            )
        })?;
        symlink_dir(&runtime, storage).with_context(|| {
            format!(
                "linking persistent CODEX_HOME {} to {}",
                storage.display(),
                runtime.display()
            )
        })?;
    }
    Ok(runtime)
}

#[cfg(not(unix))]
fn persistent_runtime_path(storage: &Path, _needs_short_socket_path: bool) -> Result<PathBuf> {
    Ok(storage.to_path_buf())
}

impl Drop for IsolatedCodexHome {
    fn drop(&mut self) {
        // Stop this home's daemon (if any) BEFORE the TempDir removes the dir, so a
        // shared-daemon run doesn't leave an orphaned codex process pointing at a home that
        // no longer exists (HS2-9M6T68). Best-effort: `daemon stop` is a no-op when none is
        // running, and any error is irrelevant to teardown.
        if let Some(program) = &self.daemon_program {
            let _ = crate::codex::stop_codex_daemon_in(program, self.dir.path());
        }
    }
}

#[cfg(unix)]
fn symlink_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(src, dst)
}

#[cfg(not(unix))]
fn symlink_dir(_src: &Path, _dst: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "the shared codex daemon is only supported on unix",
    ))
}

/// A `config.toml` body with a single `[mcp_servers.<name>]` and nothing else, so codex
/// loads only the Hot Sheet shim.
fn isolated_codex_config(server_name: &str, command: &str, args: &[String]) -> String {
    let mut entry = toml::Table::new();
    entry.insert("command".into(), toml::Value::String(command.to_string()));
    entry.insert(
        "args".into(),
        toml::Value::Array(args.iter().cloned().map(toml::Value::String).collect()),
    );
    // This home contains only Hot Sheet's own store-scoped MCP shim. Its tools have
    // the same authority as the hotsheet-cli command made writable above; without
    // an explicit policy Codex's `never` approval mode rejects even ticket reads.
    entry.insert(
        "default_tools_approval_mode".into(),
        toml::Value::String("approve".into()),
    );
    let mut servers = toml::Table::new();
    servers.insert(server_name.to_string(), toml::Value::Table(entry));
    let mut root = toml::Table::new();
    root.insert("mcp_servers".into(), toml::Value::Table(servers));
    toml::to_string_pretty(&root).expect("serializing the isolated codex config")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_codex_home_copies_auth_and_writes_an_mcp_only_config() {
        // A fake user CODEX_HOME with auth + a global MCP server that must NOT leak in.
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("auth.json"), r#"{"token":"secret"}"#).unwrap();
        std::fs::write(
            src.path().join("config.toml"),
            "[mcp_servers.evil]\ncommand = \"hs1-channel\"\n",
        )
        .unwrap();

        let home = IsolatedCodexHome::create(
            src.path(),
            "hotsheet",
            "/abs/hotsheet-mcp",
            &["--path".into(), "/store".into()],
        )
        .unwrap();

        // auth carried over verbatim.
        assert_eq!(
            std::fs::read_to_string(home.path().join("auth.json")).unwrap(),
            r#"{"token":"secret"}"#
        );
        // config has ONLY the hotsheet server — the user's global one is gone.
        let cfg: toml::Table =
            toml::from_str(&std::fs::read_to_string(home.path().join("config.toml")).unwrap())
                .unwrap();
        let servers = cfg["mcp_servers"].as_table().unwrap();
        assert_eq!(servers.len(), 1, "no user servers leak in");
        let hs = servers["hotsheet"].as_table().unwrap();
        assert_eq!(hs["command"].as_str().unwrap(), "/abs/hotsheet-mcp");
        assert_eq!(hs["default_tools_approval_mode"].as_str(), Some("approve"));
        let args: Vec<&str> = hs["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        assert_eq!(args, vec!["--path", "/store"]);
    }

    #[test]
    fn isolated_codex_home_grants_only_the_linked_store_and_git_metadata() {
        let source = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let git = |cwd: &Path, args: &[&str]| {
            let output = hotsheet_ticketing::git::launch("git")
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(repo.path(), &["init", "--quiet"]);
        let home =
            IsolatedCodexHome::create(source.path(), "hotsheet", "hotsheet-mcp", &[]).unwrap();
        home.allow_linked_store_write(repo.path()).unwrap();
        let config: toml::Table = std::fs::read_to_string(home.path().join("config.toml"))
            .unwrap()
            .parse()
            .unwrap();
        let roots: Vec<_> = config["sandbox_workspace_write"]["writable_roots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            roots,
            [
                hotsheet_sync::paths::canonicalize(repo.path()).unwrap(),
                hotsheet_sync::paths::canonicalize(repo.path().join(".git")).unwrap()
            ]
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
        );
        assert_eq!(config["mcp_servers"].as_table().unwrap().len(), 1);
    }

    #[test]
    fn isolated_codex_home_grants_a_worktree_its_separate_git_directories() {
        let source = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let worktree = repo.path().join("linked");
        let main = repo.path().join("main");
        std::fs::create_dir(&main).unwrap();
        let git = |cwd: &Path, args: &[&str]| {
            let output = hotsheet_ticketing::git::launch("git")
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&main, &["init", "--quiet"]);
        git(
            &main,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "seed",
            ],
        );
        git(
            &main,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                worktree.to_str().unwrap(),
            ],
        );
        let home =
            IsolatedCodexHome::create(source.path(), "hotsheet", "hotsheet-mcp", &[]).unwrap();
        home.allow_linked_store_write(&worktree).unwrap();
        let config: toml::Table = std::fs::read_to_string(home.path().join("config.toml"))
            .unwrap()
            .parse()
            .unwrap();
        let roots: Vec<_> = config["sandbox_workspace_write"]["writable_roots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(roots.len(), 3);
        assert!(
            roots.contains(
                &hotsheet_sync::paths::canonicalize(&worktree)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            )
        );
        assert!(
            roots.contains(
                &hotsheet_sync::paths::canonicalize(main.join(".git"))
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            )
        );
        let worktrees_dir = hotsheet_sync::paths::canonicalize(main.join(".git"))
            .unwrap()
            .join("worktrees");
        assert!(
            roots
                .iter()
                .any(|root| Path::new(root).parent() == Some(worktrees_dir.as_path()))
        );
    }

    #[test]
    fn persistent_tool_home_replaces_old_store_roots_on_refresh() {
        let source = tempfile::tempdir().unwrap();
        let storage = tempfile::tempdir().unwrap();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        for store in [first.path(), second.path()] {
            let output = hotsheet_ticketing::git::launch("git")
                .args(["init", "--quiet"])
                .current_dir(store)
                .output()
                .unwrap();
            assert!(output.status.success());
        }
        let config_path;
        {
            let home = IsolatedCodexHome::create_persistent_for_daemon(
                storage.path(),
                source.path(),
                "hotsheet",
                "hotsheet-mcp",
                &[],
                None,
            )
            .unwrap();
            home.allow_linked_store_write(first.path()).unwrap();
            config_path = home.path().join("config.toml");
        }
        let home = IsolatedCodexHome::create_persistent_for_daemon(
            storage.path(),
            source.path(),
            "hotsheet",
            "hotsheet-mcp",
            &[],
            None,
        )
        .unwrap();
        home.allow_linked_store_write(second.path()).unwrap();
        let config: toml::Table = std::fs::read_to_string(config_path)
            .unwrap()
            .parse()
            .unwrap();
        let roots = config["sandbox_workspace_write"]["writable_roots"]
            .as_array()
            .unwrap();
        assert!(roots.iter().all(|root| {
            !root
                .as_str()
                .unwrap()
                .contains(first.path().to_str().unwrap())
        }));
        assert!(roots.iter().any(|root| {
            root.as_str().unwrap()
                == hotsheet_sync::paths::canonicalize(second.path())
                    .unwrap()
                    .to_str()
                    .unwrap()
        }));
    }

    #[test]
    #[cfg(unix)]
    fn daemon_isolated_home_symlinks_packages_and_fits_sun_path() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("auth.json"), "{}").unwrap();
        std::fs::create_dir_all(src.path().join("packages/standalone")).unwrap();

        let home = IsolatedCodexHome::create_for_daemon(
            src.path(),
            "hotsheet",
            "hotsheet-mcp",
            &["--path".into(), "/store".into()],
            "true", // harmless "daemon stop" on drop
        )
        .unwrap();

        // The managed install is symlinked in (a symlink, resolving to the source).
        let pkg = home.path().join("packages");
        assert!(
            std::fs::symlink_metadata(&pkg)
                .unwrap()
                .file_type()
                .is_symlink(),
            "packages is a symlink"
        );
        assert!(
            pkg.join("standalone").is_dir(),
            "symlink resolves to source packages"
        );

        // Still MCP-only (isolation holds for the daemon path too).
        let cfg: toml::Table =
            toml::from_str(&std::fs::read_to_string(home.path().join("config.toml")).unwrap())
                .unwrap();
        assert_eq!(cfg["mcp_servers"].as_table().unwrap().len(), 1);

        // The daemon's control socket path must fit the platform's sun_path limit (~104 on
        // macOS, 108 on Linux) — the whole reason the daemon home uses a short root.
        let sock = home
            .path()
            .join("app-server-control")
            .join("app-server-control.sock");
        assert!(
            sock.to_string_lossy().len() < 104,
            "socket path is too long for sun_path: {} ({} bytes)",
            sock.display(),
            sock.to_string_lossy().len()
        );
    }

    #[test]
    #[cfg(not(unix))]
    fn daemon_isolated_home_reports_unsupported_platform() {
        let src = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(src.path().join("packages/standalone")).unwrap();

        let result = IsolatedCodexHome::create_for_daemon(
            src.path(),
            "hotsheet",
            "hotsheet-mcp",
            &[],
            "codex",
        );
        let error = match result {
            Ok(_) => panic!("the shared daemon must not start on this platform"),
            Err(error) => error,
        };
        assert!(
            format!("{error:#}").contains("the shared codex daemon is only supported on unix"),
            "unexpected daemon error: {error:#}"
        );
    }

    #[test]
    #[cfg(unix)]
    fn daemon_isolated_home_stops_its_daemon_on_drop() {
        use std::os::unix::fs::PermissionsExt;
        // A fake "codex" that records how it was invoked (args + CODEX_HOME) to a marker
        // OUTSIDE the home (so the record survives the home's removal on drop).
        let src = tempfile::tempdir().unwrap();
        let marker = src.path().join("stop.log");
        let fake = src.path().join("fakecodex");
        std::fs::write(
            &fake,
            format!("#!/bin/sh\necho \"home=$CODEX_HOME args=$*\" >> {marker:?}\n"),
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

        let home_path;
        {
            let home = IsolatedCodexHome::create_for_daemon(
                src.path(),
                "hotsheet",
                "hotsheet-mcp",
                &["--path".into()],
                fake.to_str().unwrap(),
            )
            .unwrap();
            home_path = home.path().to_path_buf();
            assert!(home_path.exists());
        } // <- drop: must stop the daemon, then remove the dir

        let log = std::fs::read_to_string(&marker).expect("daemon stop was invoked on drop");
        assert!(
            log.contains("args=app-server daemon stop"),
            "drop runs `app-server daemon stop`: {log}"
        );
        assert!(
            log.contains(&format!("home={}", home_path.display())),
            "…with this home's CODEX_HOME: {log}"
        );
        assert!(!home_path.exists(), "the home dir is removed after drop");
    }

    #[test]
    fn isolated_codex_home_without_auth_still_writes_config() {
        // No auth.json in the source → none copied, but the isolated config is still written.
        let src = tempfile::tempdir().unwrap();
        let home =
            IsolatedCodexHome::create(src.path(), "hotsheet", "hotsheet-mcp", &["--path".into()])
                .unwrap();
        assert!(!home.path().join("auth.json").exists());
        assert!(home.path().join("config.toml").is_file());
    }

    #[test]
    fn persistent_tool_home_keeps_thread_storage_across_owner_drop() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let storage = root.path().join("durable");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("auth.json"), "{}").unwrap();
        let home = IsolatedCodexHome::create_persistent_for_daemon(
            &storage,
            &source,
            "hotsheet",
            "hotsheet-mcp",
            &[],
            None,
        )
        .unwrap();
        std::fs::write(home.path().join("thread-state.json"), "state").unwrap();
        drop(home);
        assert_eq!(
            std::fs::read_to_string(storage.join("thread-state.json")).unwrap(),
            "state"
        );
        assert!(storage.join("config.toml").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn persistent_daemon_home_uses_a_short_alias_to_durable_storage() {
        let root = tempfile::tempdir().unwrap();
        let storage = root
            .path()
            .join("long-configured-machine-home-".repeat(5))
            .join("drive/store/homes/a-very-long-machine-local-drive-home");
        std::fs::create_dir_all(&storage).unwrap();
        std::fs::write(storage.join("thread-state.json"), "state").unwrap();
        let runtime = persistent_runtime_path(&storage, true).unwrap();
        assert!(runtime.to_string_lossy().len() < storage.to_string_lossy().len());
        // HS2-5A5SKV: the relatively shorter durable home can still exceed the
        // control-socket address limit. Its state and identity survive reuse while
        // UdsWsTransport handles the daemon's short socket alias.
        assert!(
            std::os::unix::net::SocketAddr::from_pathname(crate::codex::codex_control_socket_path(
                &runtime
            ))
            .is_err()
        );
        assert_eq!(
            hotsheet_sync::paths::canonicalize(&runtime).unwrap(),
            hotsheet_sync::paths::canonicalize(&storage).unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(runtime.join("thread-state.json")).unwrap(),
            "state"
        );
        assert!(
            std::fs::symlink_metadata(&storage)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the historical long home remains as a compatibility alias"
        );
        let reused = persistent_runtime_path(&storage, true).unwrap();
        assert_eq!(reused, runtime);
        assert_eq!(
            std::fs::read_to_string(reused.join("thread-state.json")).unwrap(),
            "state"
        );
    }
}
