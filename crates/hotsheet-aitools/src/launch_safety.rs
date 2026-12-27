//! HS2-103 launch safety for `hotsheet-cli trigger`.
//!
//! When we drive an AI tool headlessly, the tool (and its own MCP config) can invoke a
//! bare `hotsheet` — and on a developer's login PATH that name may resolve to an **HS1**
//! launcher, which starts HS1's production instance and can kill the running dev
//! instance (`docs/04-core-server-cli.md` §4.4 — the whole reason our binary is named
//! `hotsheet-cli`, not `hotsheet`). These helpers make a bare `trigger` safe by default:
//!
//! - [`ShimDir`] + [`prepend_path`] put a `hotsheet` → `hotsheet-cli` shim (and the CLI's
//!   own dir) at the front of the launched tool's PATH, so bare `hotsheet` hits *our*
//!   safe CLI and `hotsheet-mcp` resolves.
//! - [`assert_trigger_project_safe`] refuses to drive a tool in a project that still
//!   holds a live HS1 store unless the selected HS2 store has the matching completed-
//!   import receipt. [`assert_no_hs1`] remains the strict gate for non-trigger launches,
//!   and [`assert_hotsheet_resolves`] confirms the shim actually wins on PATH.
//! - [`mcp_command`] lets `setup` write an **absolute** `hotsheet-mcp` path, so the MCP
//!   config works even without the PATH shim.
//!
//! The primitives here are pure/injectable so they unit-test without launching anything.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

const HS1_IMPORT_RECEIPT: &str = "hotsheet-hs1-import.json";

#[derive(serde::Deserialize)]
struct Hs1ImportReceipt {
    #[serde(rename = "$hotsheetSchema")]
    schema: u32,
    #[serde(rename = "sourceProject")]
    source_project: PathBuf,
}

/// Locate the real `hotsheet-cli` that a safety shim must execute. The caller may be the
/// CLI itself, the sibling server binary, or a Cargo test under `target/*/deps`.
pub fn hotsheet_cli() -> Result<PathBuf> {
    let current = std::env::current_exe().context("locating the running Hot Sheet executable")?;
    resolve_hotsheet_cli(&current, std::env::var_os("PATH").as_deref())
}

fn resolve_hotsheet_cli(current: &Path, path: Option<&std::ffi::OsStr>) -> Result<PathBuf> {
    let binary = format!("hotsheet-cli{}", std::env::consts::EXE_SUFFIX);
    if current
        .file_name()
        .is_some_and(|name| name == binary.as_str())
    {
        return Ok(current.to_path_buf());
    }
    let parent = current
        .parent()
        .context("the running Hot Sheet executable has no parent directory")?;
    for candidate in [
        parent.join(&binary),
        parent.parent().unwrap_or(parent).join(&binary),
    ] {
        if is_executable_file(&candidate) {
            return Ok(candidate);
        }
    }
    if let Some(path) = path
        && let Some(candidate) = std::env::split_paths(path)
            .map(|dir| dir.join(&binary))
            .find(|candidate| is_executable_file(candidate))
    {
        return Ok(candidate);
    }
    bail!(
        "hotsheet-cli is not installed beside {} or on PATH",
        current.display()
    )
}

/// The `hotsheet-mcp` command string to record in a tool's MCP config — the core resolver
/// (absolute sibling next to the running binary, else the bare fallback). Re-exported here
/// for the CLI's launch paths (`IsolatedCodexHome`); the canonical impl lives in the core
/// plugins crate so the server resolves it identically (HS2-91).
pub use hotsheet_plugins::mcp_command;

/// A transient directory holding a `hotsheet` → `hotsheet-cli` shim. Cleaned on drop, so
/// keep it alive for as long as the launched tool runs.
pub struct ShimDir {
    dir: tempfile::TempDir,
}

impl ShimDir {
    /// Create the shim dir with an executable `hotsheet` that execs `hotsheet_cli`.
    pub fn create(hotsheet_cli: &Path) -> Result<Self> {
        let dir = crate::temporary::directory("hs2-shim-")
            .context("creating the launch-safety shim dir")?;
        write_shim(dir.path(), hotsheet_cli)?;
        Ok(Self { dir })
    }

    /// The shim directory (put this at the front of the child PATH).
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

#[cfg(unix)]
fn write_shim(dir: &Path, hotsheet_cli: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let shim = dir.join("hotsheet");
    // `{:?}` quotes the path, which is valid sh for ordinary install/temp paths.
    let script = format!("#!/bin/sh\nexec {hotsheet_cli:?} \"$@\"\n");
    std::fs::write(&shim, script).with_context(|| format!("writing shim {}", shim.display()))?;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
        .with_context(|| format!("chmod +x {}", shim.display()))?;
    Ok(())
}

#[cfg(not(unix))]
fn write_shim(dir: &Path, hotsheet_cli: &Path) -> Result<()> {
    let shim = dir.join("hotsheet.cmd");
    let script = format!("@echo off\r\n\"{}\" %*\r\n", hotsheet_cli.display());
    std::fs::write(&shim, script).with_context(|| format!("writing shim {}", shim.display()))
}

const MCP_CONFIG_PREFIX: &str = "hs2-mcp-";
/// A config from a build that did not record its owner is kept this long, because a session
/// started before the upgrade may still read it.
const UNOWNED_MCP_CONFIG_AGE: std::time::Duration =
    std::time::Duration::from_secs(7 * 24 * 60 * 60);

#[cfg(unix)]
pub(crate) fn process_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    // SAFETY: signal 0 only checks that the process exists; no signal is delivered.
    let signalled = unsafe { libc::kill(pid, 0) == 0 };
    // Only ESRCH proves absence; permission and unexpected probe failures keep resources.
    signalled || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(not(unix))]
pub(crate) fn process_alive(_pid: u32) -> bool {
    // Without a cheap liveness probe, keep every owned config.
    true
}

/// Remove launch-scoped Claude MCP configs (`hs2-mcp-<pid>-*.json`) whose owning process is
/// gone, and owner-less ones from older builds once they are a week old (HS2-3FCV2C). Returns
/// the removed paths. A file that cannot be read or removed is left alone.
pub(crate) fn sweep_orphaned_mcp_configs(
    dir: &Path,
    alive: impl Fn(u32) -> bool,
    now: std::time::SystemTime,
) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(rest) = name
            .to_str()
            .and_then(|name| name.strip_prefix(MCP_CONFIG_PREFIX))
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            continue;
        };
        let owner = rest
            .split_once('-')
            .and_then(|(pid, _)| pid.parse::<u32>().ok());
        let orphaned = match owner {
            Some(pid) => pid != std::process::id() && !alive(pid),
            None => entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= UNOWNED_MCP_CONFIG_AGE),
        };
        let path = entry.path();
        if orphaned
            && entry.file_type().is_ok_and(|kind| kind.is_file())
            && std::fs::remove_file(&path).is_ok()
        {
            removed.push(path);
        }
    }
    removed
}

/// Copy a tool's selected `mcpServers` JSON MCP config (the manifest's `claude-json` MCP
/// format) into a launch-scoped file with an explicit Hot Sheet home. The project config
/// stays portable; the child cannot fall back to a different machine registry if the tool
/// filters its environment (HS2-2KNVV0). Named for the format, not a tool (HS2-HSPDJM).
pub fn pin_json_mcp_home(
    source: &Path,
    server_name: &str,
    home: &Path,
    actor_id: &str,
) -> Result<tempfile::NamedTempFile> {
    let mut config: serde_json::Value = serde_json::from_slice(
        &std::fs::read(source).with_context(|| format!("reading {}", source.display()))?,
    )
    .with_context(|| format!("parsing {}", source.display()))?;
    let server = config
        .get_mut("mcpServers")
        .and_then(serde_json::Value::as_object_mut)
        .and_then(|servers| servers.get_mut(server_name))
        .and_then(serde_json::Value::as_object_mut)
        .context("Claude MCP config is missing the Hot Sheet server")?;
    let env = server
        .entry("env")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .context("Hot Sheet MCP environment must be an object")?;
    env.insert(
        "HOTSHEET_HOME".into(),
        home.to_string_lossy().into_owned().into(),
    );
    env.insert("HOTSHEET_ACTOR_ROLE".into(), "ai".into());
    env.insert("HOTSHEET_ACTOR_ID".into(), actor_id.into());
    let temp = std::env::temp_dir();
    // HS2-3FCV2C: a host that exits before dropping its launch leaves the config behind, so
    // each launch names its owner and clears the configs of launches whose process is gone.
    sweep_orphaned_mcp_configs(&temp, process_alive, std::time::SystemTime::now());
    let mut output = tempfile::Builder::new()
        .prefix(&format!("{MCP_CONFIG_PREFIX}{}-", std::process::id()))
        .suffix(".json")
        .tempfile_in(&temp)
        .context("creating launch-scoped Claude MCP config")?;
    serde_json::to_writer_pretty(&mut output, &config)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(output)
}

/// Build a child `PATH` with `dirs` prepended (in order) ahead of `base`, dropping
/// duplicates so the shim keeps priority.
pub fn prepend_path(dirs: &[&Path], base: &str) -> String {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push = |path: PathBuf, out: &mut Vec<PathBuf>| {
        if seen.insert(path.clone()) {
            out.push(path);
        }
    };
    for d in dirs {
        push((*d).to_path_buf(), &mut out);
    }
    for part in std::env::split_paths(std::ffi::OsStr::new(base)) {
        if !part.as_os_str().is_empty() {
            push(part, &mut out);
        }
    }
    std::env::join_paths(out)
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Refuse to drive a tool in a project that still holds an HS1 PGLite store. The
/// `.hotsheet/` directory itself is also used by HS2 for checkout-local metadata.
pub fn assert_no_hs1(project: &Path) -> Result<()> {
    if project.join(".hotsheet/db/PG_VERSION").is_file() {
        bail!(
            "refusing to drive a tool in {}: an HS1 store (.hotsheet/db/PG_VERSION) is present — \
             migrate or move it first (HS2-103 launch safety)",
            project.display()
        );
    }
    Ok(())
}

/// Apply the HS1 gate for a driven AI turn. A retained HS1 marker is safe only after
/// migration has durably recorded a receipt in the selected HS2 store for this exact
/// checkout. Receipt reads, parsing, and path resolution all fail closed.
pub fn assert_trigger_project_safe(project: &Path, store_path: &Path) -> Result<()> {
    if !project.join(".hotsheet/db/PG_VERSION").is_file()
        || hs1_import_receipt_matches(project, store_path)
    {
        return Ok(());
    }
    assert_no_hs1(project)
}

fn hs1_import_receipt_matches(project: &Path, store_path: &Path) -> bool {
    let Ok(contents) = std::fs::read(store_path.join(HS1_IMPORT_RECEIPT)) else {
        return false;
    };
    let Ok(receipt) = serde_json::from_slice::<Hs1ImportReceipt>(&contents) else {
        return false;
    };
    if receipt.schema != 1 || !receipt.source_project.is_absolute() {
        return false;
    }
    let (Ok(source_project), Ok(project)) = (
        hotsheet_sync::paths::canonicalize(&receipt.source_project),
        hotsheet_sync::paths::canonicalize(project),
    ) else {
        return false;
    };
    source_project == project
}

/// Assert that a bare `hotsheet` on `path` resolves to our shim — i.e. the first PATH
/// directory carrying an executable `hotsheet` is `shim_dir`.
pub fn assert_hotsheet_resolves(path: &str, shim_dir: &Path) -> Result<()> {
    match first_dir_with_executable(path, "hotsheet") {
        Some(dir) if dir == shim_dir => Ok(()),
        Some(other) => bail!(
            "launch-safety check failed: bare `hotsheet` would resolve to {} instead of the \
             Hot Sheet shim in {}",
            other.join("hotsheet").display(),
            shim_dir.display()
        ),
        None => bail!(
            "launch-safety check failed: the Hot Sheet `hotsheet` shim ({}) is not on the child PATH",
            shim_dir.display()
        ),
    }
}

fn first_dir_with_executable(path: &str, name: &str) -> Option<PathBuf> {
    std::env::split_paths(std::ffi::OsStr::new(path))
        .find(|dir| executable_named(dir, name).is_some())
}

fn executable_named(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if is_executable_file(&exact) {
        return Some(exact);
    }
    #[cfg(windows)]
    for suffix in [".exe", ".cmd", ".bat", ".com"] {
        let candidate = dir.join(format!("{name}{suffix}"));
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Resolve a manifest-declared program to an executable absolute path without invoking a
/// shell. Absolute paths are accepted directly; relative paths containing separators are
/// rejected so a project cannot substitute its own executable implicitly.
pub fn resolve_program(program: &str) -> Result<PathBuf> {
    let candidate = Path::new(program);
    if candidate.is_absolute() {
        if is_executable_file(candidate) {
            return Ok(candidate.to_path_buf());
        }
        bail!("launch program is not executable: {}", candidate.display());
    }
    if candidate.components().count() != 1 {
        bail!("launch program must be a binary name or absolute path: {program}");
    }
    let path = std::env::var("PATH").unwrap_or_default();
    first_dir_with_executable(&path, program)
        .and_then(|dir| executable_named(&dir, program))
        .with_context(|| format!("launch program '{program}' was not found on PATH"))
}

#[cfg(unix)]
fn is_executable_file(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(p: &Path) -> bool {
    p.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_3fcv2c_sweeps_configs_of_gone_launches_and_keeps_live_ones() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, "{}").unwrap();
            path
        };
        let me = std::process::id();
        let gone = write("hs2-mcp-4000001-abc123.json");
        let live = write("hs2-mcp-4000002-def456.json");
        let own = write(&format!("hs2-mcp-{me}-ghi789.json"));
        let legacy = write("hs2-mcp-Xy12Zq.json");
        let unrelated = write("other-4000001-abc.json");
        let alive = |pid: u32| pid == 4000002;
        let now = std::time::SystemTime::now();
        // A recent owner-less config may belong to a session started before the upgrade.
        let removed = sweep_orphaned_mcp_configs(dir.path(), alive, now);
        assert_eq!(removed, vec![gone.clone()]);
        for kept in [&live, &own, &legacy, &unrelated] {
            assert!(kept.exists(), "{}", kept.display());
        }
        // A week later the owner-less config is swept too; owned live ones stay.
        let later = now + UNOWNED_MCP_CONFIG_AGE + std::time::Duration::from_secs(1);
        assert_eq!(
            sweep_orphaned_mcp_configs(dir.path(), alive, later),
            vec![legacy]
        );
        assert!(live.exists() && own.exists() && unrelated.exists());
        // A missing directory sweeps nothing.
        assert!(sweep_orphaned_mcp_configs(&dir.path().join("missing"), alive, now).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn hs2_3fcv2c_the_launch_config_names_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("mcp.json");
        std::fs::write(
            &source,
            r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp"}}}"#,
        )
        .unwrap();
        let file = pin_json_mcp_home(&source, "hotsheet", dir.path(), "claude").unwrap();
        let name = file
            .path()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(
            name.starts_with(&format!("hs2-mcp-{}-", std::process::id())),
            "{name}"
        );
        assert!(process_alive(std::process::id()));
        let path = file.path().to_owned();
        drop(file);
        assert!(!path.exists());
    }

    #[test]
    fn prepend_path_puts_dirs_first_and_dedups() {
        let root = tempfile::tempdir().unwrap();
        let shim = root.path().join("shim");
        let exe = root.path().join("exe");
        let system = root.path().join("system");
        let fallback = root.path().join("fallback");
        let base = std::env::join_paths([system.as_path(), exe.as_path(), fallback.as_path()])
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let out = prepend_path(&[shim.as_path(), exe.as_path()], &base);
        // The shim and executable lead; the duplicate executable in the base is dropped.
        assert_eq!(
            std::env::split_paths(std::ffi::OsStr::new(&out)).collect::<Vec<_>>(),
            vec![shim, exe, system, fallback]
        );
    }

    #[test]
    fn prepend_path_handles_an_empty_base() {
        assert_eq!(prepend_path(&[Path::new("/shim")], ""), "/shim");
    }

    #[test]
    fn resolves_cli_beside_server_or_above_a_cargo_test() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        let deps = bin.join("deps");
        std::fs::create_dir_all(&deps).unwrap();
        let cli = bin.join(format!("hotsheet-cli{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&cli, "cli").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let server = bin.join(format!("hotsheet-server{}", std::env::consts::EXE_SUFFIX));
        let test = deps.join(format!("http-test{}", std::env::consts::EXE_SUFFIX));
        assert_eq!(resolve_hotsheet_cli(&server, None).unwrap(), cli);
        assert_eq!(resolve_hotsheet_cli(&test, None).unwrap(), cli);
    }

    #[test]
    fn assert_no_hs1_flags_a_legacy_store() {
        let dir = tempfile::tempdir().unwrap();
        assert!(assert_no_hs1(dir.path()).is_ok());
        std::fs::create_dir_all(dir.path().join(".hotsheet/db")).unwrap();
        std::fs::write(dir.path().join(".hotsheet/db/PG_VERSION"), "17").unwrap();
        let err = assert_no_hs1(dir.path()).unwrap_err().to_string();
        assert!(err.contains("HS1 store"), "{err}");
    }

    #[test]
    fn trigger_allows_a_retained_hs1_store_only_for_its_completed_import() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let store = root.path().join("tickets.hs2");
        std::fs::create_dir_all(project.join(".hotsheet/db")).unwrap();
        std::fs::create_dir(&store).unwrap();
        std::fs::write(project.join(".hotsheet/db/PG_VERSION"), "17").unwrap();

        assert!(assert_trigger_project_safe(&project, &store).is_err());
        std::fs::write(
            store.join(HS1_IMPORT_RECEIPT),
            serde_json::json!({
                "$hotsheetSchema": 1,
                "sourceProject": hotsheet_sync::paths::canonicalize(&project).unwrap(),
            })
            .to_string(),
        )
        .unwrap();

        assert!(assert_trigger_project_safe(&project, &store).is_ok());
        assert!(assert_no_hs1(&project).is_err());
    }

    #[test]
    fn trigger_rejects_unrelated_or_invalid_import_receipts() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let other = root.path().join("other");
        let store = root.path().join("tickets.hs2");
        std::fs::create_dir_all(project.join(".hotsheet/db")).unwrap();
        std::fs::create_dir(&other).unwrap();
        std::fs::create_dir(&store).unwrap();
        std::fs::write(project.join(".hotsheet/db/PG_VERSION"), "17").unwrap();

        for receipt in [
            serde_json::json!({
                "$hotsheetSchema": 1,
                "sourceProject": hotsheet_sync::paths::canonicalize(&other).unwrap(),
            })
            .to_string(),
            r#"{"$hotsheetSchema":1,"sourceProject":"relative/project"}"#.to_string(),
            serde_json::json!({
                "$hotsheetSchema": 2,
                "sourceProject": hotsheet_sync::paths::canonicalize(&project).unwrap(),
            })
            .to_string(),
            serde_json::json!({
                "sourceProject": hotsheet_sync::paths::canonicalize(&project).unwrap(),
            })
            .to_string(),
            "not json".to_string(),
        ] {
            std::fs::write(store.join(HS1_IMPORT_RECEIPT), receipt).unwrap();
            let err = assert_trigger_project_safe(&project, &store)
                .unwrap_err()
                .to_string();
            assert!(err.contains("HS1 store"), "{err}");
        }
    }

    #[test]
    fn shim_execs_the_cli_and_wins_on_path() {
        // HS2-1H407P: Windows writes a `hotsheet.cmd` shim and joins PATH with `;`, so the
        // fixture uses each platform's native shim name, CLI script, and PATH separator.
        let cli = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let cli_bin = {
            use std::os::unix::fs::PermissionsExt;
            let bin = cli.path().join("hotsheet-cli");
            std::fs::write(&bin, "#!/bin/sh\necho ran-cli\n").unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            bin
        };
        #[cfg(not(unix))]
        let cli_bin = {
            let bin = cli.path().join("hotsheet-cli.cmd");
            std::fs::write(&bin, "@echo ran-cli\r\n").unwrap();
            bin
        };
        let shim = ShimDir::create(&cli_bin).unwrap();
        let shim_file = shim.path().join(if cfg!(unix) {
            "hotsheet"
        } else {
            "hotsheet.cmd"
        });
        assert!(shim_file.is_file());

        // The shim must win over another `hotsheet` later on PATH.
        let other = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let other_hs = other.path().join("hotsheet");
            std::fs::write(&other_hs, "#!/bin/sh\necho hs1\n").unwrap();
            std::fs::set_permissions(&other_hs, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(windows)]
        std::fs::write(other.path().join("hotsheet.cmd"), "@echo hs1\r\n").unwrap();
        let path = prepend_path(&[shim.path(), other.path()], "");
        assert!(assert_hotsheet_resolves(&path, shim.path()).is_ok());

        // If the shim isn't first, the check fails because it finds the other `hotsheet`.
        let unsafe_path = std::env::join_paths([other.path(), shim.path()])
            .unwrap()
            .into_string()
            .unwrap();
        let err = assert_hotsheet_resolves(&unsafe_path, shim.path())
            .unwrap_err()
            .to_string();
        assert!(err.contains("instead of the Hot Sheet shim"), "{err}");

        // Running the shim actually execs the CLI.
        let out = std::process::Command::new(&shim_file).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ran-cli");
    }

    #[test]
    fn assert_hotsheet_resolves_errors_when_absent() {
        let shim = tempfile::tempdir().unwrap();
        assert!(assert_hotsheet_resolves("/usr/bin:/bin", shim.path()).is_err());
    }

    #[test]
    fn resolve_program_finds_path_binary_and_rejects_relative_paths() {
        assert!(resolve_program("sh").unwrap().is_absolute());
        assert!(resolve_program("./tool").is_err());
    }

    // `mcp_command` now lives in `hotsheet-plugins` (its resolver is tested there, HS2-91).
}
