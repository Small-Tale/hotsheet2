//! Shared logic for the Hot Sheet CLI binaries.
//!
//! Holds the HS1 **import** path (the pglite-free half of migration — it only reads a
//! portable JSON) plus the store's git helpers, so both binaries can reuse it with no
//! format drift:
//! - `hotsheet` (the main CLI) uses `run_import` for its `import` command.
//! - `hotsheet-migrate` (the standalone, disposable migrator) uses `run_migrate`,
//!   which spawns the Node exporter and then imports.
//!
//! Migration lives in its own binary on purpose: it's rarely used, one-time, and
//! needs Node + the bundled exporter — none of which the always-on ticket commands
//! should carry (`docs/07-migration.md` §7.2).

pub mod broken_pipe;
pub mod default_tool;
/// Moved to the plugin host so the server needs no CLI dependency (HS2-JK8Z75, HS2-2RZVFF).
pub use hotsheet_plugin_host::code_plugin;
pub mod import;
mod import_completion;
pub mod import_recovery;
mod import_timestamps;
pub mod merge_pending;
pub mod migration_progress;
pub mod notify_watch;
pub mod process_liveness;
pub use import_completion::{
    back_up as back_up_hs1_import, back_up_store, prepare_backup as prepare_hs1_backup,
    verify_backup as verify_hs1_backup,
};
// Launch-safety machinery lives in the shared `hotsheet-aitools` crate (so the server can
// reuse it too, HS2-1TY7GC); re-exported here to keep the `hotsheet_cli::launch_safety` path.
pub use hotsheet_aitools::launch_safety;
// Keep the CLI library path available for existing consumers (HS2-X26K4Z).
pub use hotsheet_aitools::launched_env;
pub mod permission_hook;
pub mod plugin;
pub mod publication_ci;
// Keep the CLI library path available for existing consumers.
pub use hotsheet_remotes as remote_servers;
#[path = "../../hotsheet-server/src/source_revision.rs"]
#[allow(
    dead_code,
    reason = "HS2-N9267G: shared source_revision module; the CLI uses a subset"
)]
mod source_revision;
pub mod sync_ai;
pub mod workloop;

// HS2-JK8Z75: preserve CLI library paths while the applications import their owners.
pub use hotsheet_coordination::{self as coordination, provisional_claims};
pub use hotsheet_launch::{
    external_launch, job_control, job_files, job_process, job_reporting, setup, sync_kick,
};
pub use hotsheet_orchestration as orchestration;

/// Install the stderr diagnostics subscriber shared by `hotsheet-cli` and `hotsheet-migrate`.
/// Library crates log through `tracing` (HS2-74JG7Z), so a binary without a subscriber would
/// drop their warnings. Diagnostics belong to stderr so structured command output stays on
/// stdout. `RUST_LOG` overrides the default `warn` level.
pub fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    // Keep an installed subscriber if initialization was already done.
    // Ignore diagnostic writes when a caller closes stderr.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_target(false)
        .log_internal_errors(false)
        .try_init();
}

/// Emit the local build/source revision for the bridge's binary selection probe.
/// Both CLI binaries handle this before parsing their normal commands or opening a store.
/// `--build-revision` prints only the embedded revision, without hashing the source tree
/// (HS2-7JGDCC).
pub fn print_revision_status_if_requested() -> bool {
    if std::env::args_os().len() != 2 {
        return false;
    }
    let argument = std::env::args_os().nth(1);
    let monitor = source_revision::SourceRevisionMonitor::current_build();
    if argument.as_deref() == Some(std::ffi::OsStr::new("--build-revision")) {
        println!(
            "{}",
            serde_json::json!({ "build_revision": monitor.build_revision() })
        );
        return true;
    }
    if argument.as_deref() != Some(std::ffi::OsStr::new("--revision-status")) {
        return false;
    }
    let status = monitor.status();
    println!(
        "{}",
        serde_json::json!({
            "build_revision": status.build_revision,
            "source_revision": status.source_revision,
            "source_stale": status.source_stale,
                "source_unavailable_reason": status.source_unavailable_reason,
        })
    );
    true
}

pub use setup::{SetupReport, run_setup};

/// Default index DB path for a store using the process's Hot Sheet home.
pub fn default_index_path(store: &hotsheet_ticketing::FsStore) -> anyhow::Result<PathBuf> {
    Ok(hotsheet_index::default_index_path(
        &hotsheet_plugins::hotsheet_home(),
        store.root(),
    )?)
}

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::store_git::StoreGitOwner;
use hotsheet_ticketing::{FsStore, StoreMetadata};

use crate::import::{ExportFile, ImportSummary, import_with_progress};

/// The per-machine link file a code repo drops to point at its **standalone** ticket store
/// (`docs/02` §2.8, HS2-5CXKZ0). Gitignored — the store path is absolute + machine-local.
pub const STORE_LINK: &str = ".hotsheet2/store";
const LEGACY_STORE_LINK: &str = ".hotsheet/store";
pub const HS1_IMPORT_RECEIPT: &str = "hotsheet-hs1-import.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSourceDiscovery {
    pub selected: Option<PathBuf>,
    pub candidates: Vec<PathBuf>,
}

pub fn select_launch_candidate(candidates: &[PathBuf], one_based: usize) -> Option<PathBuf> {
    one_based
        .checked_sub(1)
        .and_then(|index| candidates.get(index))
        .cloned()
}

/// The worker id `hotsheet-cli launch` gives a session: the tool plus a short random suffix
/// drawn from `nonce`, unique enough to tell concurrent sessions apart (HS2-1VAW1C).
pub fn launch_worker_id(tool: &str, nonce: &ulid::Ulid) -> String {
    let text = nonce.to_string().to_ascii_lowercase();
    hotsheet_aitools::session_worker_id(tool, &text[text.len() - 8..])
}

/// The exit code a wrapper should report for its child: the child's own code, or `128 + signal`
/// when a signal ended it, as a shell would.
pub fn exit_code_of(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    1
}

/// Root that owns project-scoped AI-tool setup when an interactive launch begins in a
/// subdirectory. Prefer the nearest checkout/store marker; a standalone directory remains
/// its own root. This keeps `.codex/hooks.json` discoverable from nested working directories.
pub fn launch_project_root(start: &Path) -> PathBuf {
    let start = hotsheet_sync::paths::canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
    start
        .ancestors()
        .find(|dir| {
            dir.join(".git").exists()
                || dir.join(STORE_LINK).is_file()
                || dir.join(LEGACY_STORE_LINK).is_file()
        })
        .map(Path::to_path_buf)
        .unwrap_or(start)
}

/// Resolve registered/legacy launch sources and conservatively discover valid sibling
/// `.hs2` stores. A selected source is authoritative; candidates require caller choice.
pub fn discover_launch_sources(
    project: &Path,
    registry: &hotsheet_ticketing::checkouts::CheckoutRegistry,
) -> Result<LaunchSourceDiscovery> {
    let project = hotsheet_sync::paths::canonicalize(project)
        .with_context(|| format!("project path does not exist: {}", project.display()))?;
    let registered = match registry.resolve(project.to_string_lossy().as_ref()) {
        Ok(checkout) => Some(checkout),
        Err(hotsheet_ticketing::checkouts::CheckoutError::NotFound(_)) => None,
        Err(error) => return Err(error.into()),
    };
    if let Some(checkout) = registered.as_ref()
        && let Some(default) = checkout.default_source.as_deref()
        && let Some(source) = checkout.source(default)
    {
        if source.is_external_provider() {
            bail!(
                "checkout default source '{default}' is {}; interactive launch currently requires a git source",
                source.provider
            );
        }
        let path = PathBuf::from(&source.locator);
        if FsStore::open(&path).is_ok() {
            return Ok(LaunchSourceDiscovery {
                selected: Some(path),
                candidates: Vec::new(),
            });
        }
    }
    let linked = resolve_store_path(PathBuf::from("."), &project);
    if linked != Path::new(".") && FsStore::open(&linked).is_ok() {
        return Ok(LaunchSourceDiscovery {
            selected: Some(hotsheet_sync::paths::canonicalize(&linked).unwrap_or(linked)),
            candidates: Vec::new(),
        });
    }
    let mut candidates = registered
        .into_iter()
        .flat_map(|checkout| checkout.sources)
        .filter(|source| source.is_native_store())
        .map(|source| PathBuf::from(source.locator))
        .filter(|path| FsStore::open(path).is_ok())
        .collect::<Vec<_>>();
    if let Some(parent) = project.parent() {
        for entry in std::fs::read_dir(parent)?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) == Some("hs2")
                && FsStore::open(&path).is_ok()
            {
                candidates.push(hotsheet_sync::paths::canonicalize(&path).unwrap_or(path));
            }
        }
    }
    candidates.sort_by_key(|path| {
        let exact = PathBuf::from(format!("{}.hs2", project.display()));
        (path != &exact, path.clone())
    });
    candidates.dedup();
    Ok(LaunchSourceDiscovery {
        selected: None,
        candidates,
    })
}

/// Resolve which store directory a command operates on (HS2-5CXKZ0), so `hotsheet-cli` run
/// inside a **code** repo finds its separate ticket store without `-C` every time:
/// 1. an explicit `-C <path>` (anything but the default `.`) wins;
/// 2. else `$HOTSHEET_STORE`;
/// 3. else walk up from `cwd` for a [`STORE_LINK`] file (written by `hotsheet-cli link`),
///    falling back to the legacy `.hotsheet/store` location;
/// 4. else the requested path (`.`).
pub fn resolve_store_path(requested: PathBuf, cwd: &Path) -> PathBuf {
    if requested != Path::new(".") {
        return requested;
    }
    if let Some(p) = std::env::var_os("HOTSHEET_STORE").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        for link in [STORE_LINK, LEGACY_STORE_LINK] {
            if let Ok(s) = std::fs::read_to_string(d.join(link)) {
                let linked = s.trim();
                if !linked.is_empty() {
                    return PathBuf::from(linked);
                }
            }
        }
        dir = d.parent();
    }
    requested
}

/// Link the current directory (a code repo) to an owned or designated ticket `store`:
/// verify the store, write its absolute path to `.hotsheet2/store`, and gitignore that link
/// (it's machine-local). So later `hotsheet-cli` calls here resolve to the store with no `-C`.
pub fn link_store(store: &Path, project_dir: &Path) -> Result<PathBuf> {
    let abs = hotsheet_sync::paths::canonicalize(store)
        .with_context(|| format!("store path does not exist: {}", store.display()))?;
    FsStore::open(&abs).with_context(|| format!("{} is not a Hot Sheet store", abs.display()))?;
    // HS2-726EXJ: only an owned or designated Git store becomes a project's ticket source.
    hotsheet_ticketing::store_git::admit_store(
        &abs,
        hotsheet_ticketing::store_git::StoreRole::TicketSource,
    )?;
    let hs = project_dir.join(".hotsheet2");
    std::fs::create_dir_all(&hs)?;
    std::fs::write(hs.join("store"), format!("{}\n", abs.display()))?;
    // HS2-61ZMVA: the managed `.hotsheet2/` block keeps the machine-local link ignored.
    let report = hotsheet_ticketing::project_gitignore::ensure_project_block(project_dir)?;
    hotsheet_ticketing::project_gitignore::warn_conflicts(&report);
    // HS2-X76TFB: headless linking registers the same repository-local merge drivers
    // as server hosting, without changing committed attributes or publishing the branch.
    if hotsheet_ticketing::merge_driver::ensure_registered(&abs, merge_driver_program().as_deref())
        == hotsheet_ticketing::merge_driver::MergeDriverStatus::Missing
    {
        eprintln!(
            "warning: the local ticket or roster merge driver could not be registered; run hotsheet-cli doctor to repair it"
        );
    }
    Ok(abs)
}

/// Read a `hotsheet-export.json` and import it into the store (creating the store on
/// first import). Prints progress + warnings and commits; returns the summary so the
/// caller can phrase the final line.
pub fn run_import(store_path: &Path, export_file: &Path, prefix: &str) -> Result<ImportSummary> {
    run_import_with_progress(store_path, export_file, prefix, &mut |_| {})
}

pub fn run_import_with_progress(
    store_path: &Path,
    export_file: &Path,
    prefix: &str,
    observe: migration_progress::ProgressObserver<'_>,
) -> Result<ImportSummary> {
    let export = ExportFile::read_supported(export_file)?;

    // Create the store on first import, preferring the export's own prefix.
    let init_prefix = export.project.ticket_prefix.as_deref().unwrap_or(prefix);
    let store = open_or_create_import_store(store_path, init_prefix)?;

    let base_dir = export_file.parent().unwrap_or_else(|| Path::new("."));
    let summary = import_with_progress(&store, &export, base_dir, observe)?;
    observe(migration_progress::MigrationProgress::phase(
        "commit_import",
    ));
    // A retry may only repair attachments or remove a verified copy checkpoint.
    // The helper is a no-op when a completed re-import has no staged changes.
    git_commit_all(
        store_path,
        &format!("Import {} tickets from Hot Sheet 1", summary.written),
    );
    Ok(summary)
}

/// Open the import destination, creating it only when no store exists there yet
/// (HS2-D0XKZS). Re-initializing rewrites `hotsheet-store.json`, so any other open
/// failure (an unreadable or dangling metadata entry, a permission error) is returned
/// with context instead of silently replacing the store's prefix and settings.
fn open_or_create_import_store(store_path: &Path, init_prefix: &str) -> Result<FsStore> {
    let open_error = match FsStore::open(store_path) {
        Ok(store) => return Ok(store),
        Err(error) => error,
    };
    let metadata_path = store_path.join(hotsheet_ticketing::STORE_METADATA_FILE);
    match std::fs::symlink_metadata(&metadata_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let (store, _) = init_store(store_path, &StoreMetadata::new(init_prefix))?;
            register_merge_driver(store_path);
            Ok(store)
        }
        Err(error) => Err(anyhow::Error::new(open_error).context(format!(
            "cannot inspect {} ({error}); refusing to re-initialize the store during import",
            metadata_path.display()
        ))),
        Ok(_) => Err(anyhow::Error::new(open_error).context(format!(
            "{} exists but could not be opened as a Hot Sheet store; refusing to re-initialize it during import. Repair or restore the store metadata, then retry",
            metadata_path.display()
        ))),
    }
}

/// Migrate a Hot Sheet 1 project in one step: run the Node exporter against a COPY of
/// `hotsheet_dir`'s database into a temp export, then import it.
pub fn run_migrate(
    store_path: &Path,
    hotsheet_dir: &Path,
    prefix: &str,
    migrator: Option<PathBuf>,
) -> Result<ImportSummary> {
    run_migrate_with_progress(store_path, hotsheet_dir, prefix, migrator, &mut |_| {})
}

pub fn run_migrate_with_progress(
    store_path: &Path,
    hotsheet_dir: &Path,
    prefix: &str,
    migrator: Option<PathBuf>,
    observe: migration_progress::ProgressObserver<'_>,
) -> Result<ImportSummary> {
    use migration_progress::MigrationProgress;
    let export_mjs = resolve_migrator(migrator)?;
    import_completion::invalidate(store_path)?;

    // A private temp dir for the export JSON + staged attachments. The exporter only
    // ever opens a COPY of the source database (read-only).
    let staging = tempfile::Builder::new()
        .prefix("hotsheet-migrate-")
        .tempdir()?;
    let export_json = staging.path().join("hotsheet-export.json");

    eprintln!("Exporting {} …", hotsheet_dir.display());
    observe(MigrationProgress::phase("export_start"));
    let mut command = hotsheet_ticketing::git::launch("node");
    command
        .arg(&export_mjs)
        .arg(hotsheet_dir)
        .arg("--out")
        .arg(&export_json)
        .arg("--progress-json")
        .stdout(Stdio::piped());
    let mut child = hotsheet_process_journal::LaunchContext {
        journal: hotsheet_process_journal::ProcessJournal::at(hotsheet_plugins::hotsheet_home()),
        supervisor: "hotsheet-cli",
        purpose: hotsheet_process_journal::Purpose::CliMigrator,
        project_id: Some(hotsheet_tls::project_id(store_path)),
        session_id: None,
        binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
    }
    .spawn(&mut command)
    .with_context(|| {
        format!(
            "running the migrator ({}) — is Node installed?",
            export_mjs.display()
        )
    })?;
    // The exporter flushes NDJSON records as work completes. Read incrementally;
    // diagnostics stay on stderr and never become authoritative result counts.
    let output = child
        .stdout
        .take()
        .context("exporter stdout was not piped")?;
    for line in BufReader::new(output).lines() {
        let line = line?;
        match migration_progress::parse_migrator_progress(&line) {
            Some(event) => observe(event),
            None => eprintln!("{line}"),
        }
    }
    let status = child.wait()?;
    if !status.success() {
        bail!("migrator export failed ({status})");
    }

    let result = run_import_with_progress(store_path, &export_json, prefix, observe);
    if let Ok(summary) = &result {
        observe(MigrationProgress::phase("verify_import"));
        import_completion::verify_export(store_path, &export_json)?;
        let source =
            hotsheet_sync::paths::canonicalize(hotsheet_dir.parent().unwrap_or(hotsheet_dir))
                .unwrap_or_else(|_| hotsheet_dir.to_path_buf());
        let receipt = serde_json::json!({
            "$hotsheetSchema": 1,
            "sourceProject": source,
            "tickets": summary.written + summary.skipped,
            "attachments": summary.attachments,
        });
        std::fs::write(
            store_path.join(HS1_IMPORT_RECEIPT),
            serde_json::to_string_pretty(&receipt)? + "\n",
        )?;
        observe(MigrationProgress::phase("commit_receipt"));
        git_commit_all(store_path, "Record completed Hot Sheet 1 import");
        import_completion::record(store_path, &source)?;
    }
    result
}

/// Find the Node exporter: an explicit path, `$HOTSHEET_MIGRATOR`, or a few locations
/// relative to the CWD / executable.
pub fn resolve_migrator(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        if p.is_file() {
            return Ok(p);
        }
        bail!("migrator not found at {}", p.display());
    }
    if let Ok(env) = std::env::var("HOTSHEET_MIGRATOR") {
        let p = PathBuf::from(env);
        if p.is_file() {
            return Ok(p);
        }
    }
    let mut candidates = vec![PathBuf::from("migrator/src/export.mjs")];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("../../migrator/src/export.mjs"));
        candidates.push(dir.join("../../../migrator/src/export.mjs"));
    }
    candidates
        .into_iter()
        .find(|c| c.is_file())
        .with_context(|| {
            "could not find the migrator (migrator/src/export.mjs); \
         pass --migrator <path> or set HOTSHEET_MIGRATOR"
                .to_string()
        })
}

/// Initialize (or re-initialize) the store at `path` and settle its Git repository. The
/// one path `init`, `init --standalone`, `bootstrap`, import, and the GUI launch flow share
/// (HS2-V6JEBR); see [`FsStore::init_with_repository`].
pub fn init_store(path: &Path, metadata: &StoreMetadata) -> Result<(FsStore, StoreGitOwner)> {
    FsStore::init_with_repository(path, metadata)
        .with_context(|| format!("initializing store at {}", path.display()))
}

/// Make sure a repository owns the existing store directory at `path`
/// ([`hotsheet_ticketing::store_git::ensure_store_repository`], HS2-V6JEBR).
pub fn ensure_store_repository(path: &Path) -> Result<StoreGitOwner> {
    Ok(hotsheet_ticketing::store_git::ensure_store_repository(
        path,
    )?)
}

/// The exact commands that record a designated root's files in its enclosing repository,
/// scoped to the store's own paths so nothing else the user staged is committed.
pub fn designated_commit_steps(owner: &StoreGitOwner, message: &str) -> Option<Vec<String>> {
    let StoreGitOwner::Designated {
        toplevel, prefix, ..
    } = owner
    else {
        return None;
    };
    let quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
    let toplevel = quote(&toplevel.to_string_lossy());
    let prefix = quote(prefix.trim_end_matches('/'));
    let message = quote(message);
    Some(vec![
        format!("git -C {toplevel} add -A -- {prefix}"),
        format!("git -C {toplevel} commit -m {message} --only -- {prefix}"),
    ])
}

/// The `.gitattributes` line that routes ticket files through the semantic merge driver.
const MERGE_ATTR_LINE: &str = hotsheet_ticketing::merge_driver::ATTRIBUTE_LINE;

/// The `hotsheet-cli` executable that implements `merge-driver`, even when this library
/// runs inside another Hot Sheet binary.
fn merge_driver_program() -> Option<PathBuf> {
    hotsheet_ticketing::merge_driver::program()
        .or_else(|| hotsheet_aitools::launch_safety::hotsheet_cli().ok())
}

/// Register the semantic merge driver in a store (HS2-18, HS2-9TV6A2, docs/02 §2.7): the
/// committed `.gitattributes` line, so every clone routes `tickets/**/*.md` through
/// `merge=hotsheet-ticket`, plus this checkout's local `info/attributes` line and driver
/// command, which apply even when a merged tree lacks `.gitattributes`.
///
/// HS2-WNPX98: it also pins the store's line endings the same two ways, so Git never
/// converts ticket files to CRLF: the committed `* -text` line, for a plain `git clone`,
/// and this checkout's `info/attributes` line, which repairs CRLF copies the first time.
/// Best-effort + idempotent — safe to re-run (e.g. from `init` or a repair).
pub fn register_merge_driver(
    store_path: &Path,
) -> hotsheet_ticketing::merge_driver::MergeDriverStatus {
    // .gitattributes — append each line once, preserving any existing rules.
    let ga = store_path.join(".gitattributes");
    let existing = std::fs::read_to_string(&ga).unwrap_or_default();
    let mut content = existing.clone();
    for (comment, line) in [
        (
            "# Hot Sheet semantic ticket merge (HS2-18)",
            MERGE_ATTR_LINE,
        ),
        (
            "# Hot Sheet people roster merge (HS2-WWH6Q3)",
            hotsheet_ticketing::merge_driver::ROSTER_ATTRIBUTE_LINE,
        ),
        (
            "# Hot Sheet store files are byte-exact, never converted to CRLF (HS2-WNPX98)",
            hotsheet_ticketing::line_endings::COMMITTED_LINE,
        ),
    ] {
        if content.lines().any(|l| l.trim() == line) {
            continue;
        }
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(comment);
        content.push('\n');
        content.push_str(line);
        content.push('\n');
    }
    if content != existing
        && let Err(e) = std::fs::write(&ga, content)
    {
        eprintln!("warning: could not write {}: {e}", ga.display());
    }
    hotsheet_ticketing::line_endings::ensure_pinned(store_path);
    hotsheet_ticketing::merge_driver::ensure_registered(
        store_path,
        merge_driver_program().as_deref(),
    )
}

/// Whether ticket merges in this checkout go through the semantic merge driver: the local
/// attribute and a runnable driver command (`hotsheet doctor` checks this).
pub fn merge_driver_registered(store_path: &Path) -> bool {
    hotsheet_ticketing::merge_driver::status(store_path).applies()
}

/// Best-effort commit of everything under the store `path` (warns on failure; files are
/// already written). A clean index is the expected result of an idempotent operation, so
/// it is not a commit failure and must not produce a warning.
///
/// HS2-V6JEBR: staging and the commit are scoped to the store directory (`-- .`), so a
/// designated root never stages or commits the rest of its enclosing work tree, and
/// paths the user staged elsewhere stay staged. A store no repository owns is not
/// committed into an enclosing checkout; the warning names the recovery instead.
pub fn git_commit_all(path: &Path, message: &str) {
    let owner = FsStore::git_owner_at(path);
    if let Some(diagnostic) = owner.diagnostic(path) {
        eprintln!("warning: not committing: {diagnostic}");
        return;
    }
    run_git(path, &["add", "-A", "--", "."]);
    match hotsheet_ticketing::git::command()
        .current_dir(path)
        .args(["diff", "--cached", "--quiet", "--", "."])
        .status()
    {
        Ok(status) if status.success() => return,
        Ok(status) if status.code() == Some(1) => {}
        Ok(status) => {
            eprintln!("warning: git diff --cached --quiet -- exited with {status}");
            return;
        }
        Err(err) => {
            eprintln!("warning: could not run git diff --cached --quiet --: {err}");
            return;
        }
    }
    run_git(
        path,
        &["commit", "--quiet", "-m", message, "--only", "--", "."],
    );
}

fn run_git(path: &Path, args: &[&str]) {
    match hotsheet_ticketing::git::command()
        .current_dir(path)
        .args(args)
        .output()
    {
        Ok(output) => {
            // Hooks may write to stdout even for quiet Git commands. Preserve all
            // diagnostics on stderr so machine migration stdout stays valid NDJSON.
            eprint!("{}", String::from_utf8_lossy(&output.stdout));
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            if !output.status.success() {
                eprintln!(
                    "warning: git {} exited with {}",
                    args.join(" "),
                    output.status
                );
            }
        }
        Err(err) => eprintln!("warning: could not run git {}: {err}", args.join(" ")),
    }
}

#[cfg(test)]
mod store_link_tests {
    use super::*;

    #[test]
    fn explicit_c_wins_and_a_missing_link_is_the_requested_path() {
        let tmp = tempfile::tempdir().unwrap();
        // An explicit non-"." path is returned as-is.
        assert_eq!(
            resolve_store_path(PathBuf::from("/some/store"), tmp.path()),
            PathBuf::from("/some/store")
        );
        // No link anywhere up the tree → the requested "." (env not set in this scope).
        // (HOTSHEET_STORE is process-global, so only assert the walk-up when unset.)
        if std::env::var_os("HOTSHEET_STORE").is_none() {
            assert_eq!(
                resolve_store_path(PathBuf::from("."), tmp.path()),
                PathBuf::from(".")
            );
        }
    }

    #[test]
    fn link_store_writes_a_gitignored_pointer_that_resolves_from_a_subdir() {
        // A standalone store + a separate code repo that links to it.
        let store_dir = tempfile::tempdir().unwrap();
        FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
        let code = tempfile::tempdir().unwrap();
        let nested = code.path().join("src").join("deep");
        std::fs::create_dir_all(&nested).unwrap();

        let abs = link_store(store_dir.path(), code.path()).unwrap();
        assert_eq!(
            abs,
            hotsheet_sync::paths::canonicalize(store_dir.path()).unwrap()
        );
        // The link file + a gitignore entry were written.
        let linked = std::fs::read_to_string(code.path().join(STORE_LINK)).unwrap();
        assert_eq!(linked.trim(), abs.display().to_string());
        let gi = std::fs::read_to_string(code.path().join(".gitignore")).unwrap();
        // HS2-61ZMVA: the managed block, not a per-file line, ignores the link.
        assert!(
            gi.lines().any(|l| l.trim() == "/.hotsheet2/*"),
            "link is gitignored"
        );

        // Resolving from a nested subdir walks up and finds the store (no -C).
        if std::env::var_os("HOTSHEET_STORE").is_none() {
            assert_eq!(resolve_store_path(PathBuf::from("."), &nested), abs);
        }
    }

    #[test]
    fn canonical_store_link_wins_over_the_legacy_hs1_shared_location() {
        if std::env::var_os("HOTSHEET_STORE").is_some() {
            return;
        }
        let code = tempfile::tempdir().unwrap();
        let canonical = code.path().join("canonical.hs2");
        let legacy = code.path().join("legacy.hs2");
        std::fs::create_dir_all(code.path().join(".hotsheet2")).unwrap();
        std::fs::create_dir_all(code.path().join(".hotsheet")).unwrap();
        std::fs::write(
            code.path().join(STORE_LINK),
            canonical.as_os_str().as_encoded_bytes(),
        )
        .unwrap();
        std::fs::write(
            code.path().join(LEGACY_STORE_LINK),
            legacy.as_os_str().as_encoded_bytes(),
        )
        .unwrap();

        assert_eq!(
            resolve_store_path(PathBuf::from("."), code.path()),
            canonical
        );

        std::fs::remove_file(code.path().join(STORE_LINK)).unwrap();
        assert_eq!(resolve_store_path(PathBuf::from("."), code.path()), legacy);
    }

    #[test]
    fn link_store_rejects_a_non_store_path() {
        let not_store = tempfile::tempdir().unwrap();
        let code = tempfile::tempdir().unwrap();
        assert!(link_store(not_store.path(), code.path()).is_err());
    }

    #[test]
    fn launch_discovery_covers_zero_one_multiple_registered_and_cancelled_choices() {
        if std::env::var_os("HOTSHEET_STORE").is_some() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("app");
        std::fs::create_dir(&project).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("checkouts.json"),
        );
        assert!(
            discover_launch_sources(&project, &registry)
                .unwrap()
                .candidates
                .is_empty()
        );

        let exact = root.path().join("app.hs2");
        FsStore::init_git(&exact, &StoreMetadata::new("HS")).unwrap();
        let one = discover_launch_sources(&project, &registry).unwrap();
        assert_eq!(
            one.candidates,
            vec![hotsheet_sync::paths::canonicalize(&exact).unwrap()]
        );

        let other = root.path().join("shared.hs2");
        FsStore::init_git(&other, &StoreMetadata::new("SH")).unwrap();
        let multiple = discover_launch_sources(&project, &registry).unwrap();
        assert_eq!(multiple.candidates.len(), 2);
        assert_eq!(select_launch_candidate(&multiple.candidates, 0), None);
        assert_eq!(
            select_launch_candidate(&multiple.candidates, 1),
            Some(hotsheet_sync::paths::canonicalize(&exact).unwrap())
        );

        registry
            .register(&project, None, None, vec![other.clone()])
            .unwrap();
        assert_eq!(
            discover_launch_sources(&project, &registry)
                .unwrap()
                .selected,
            Some(hotsheet_sync::paths::canonicalize(&other).unwrap())
        );
    }

    #[test]
    fn launch_discovery_rejects_a_same_path_replacement_for_an_unreviewed_legacy_link() {
        if std::env::var_os("HOTSHEET_STORE").is_some() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("app");
        let linked = root.path().join("app.hs2");
        std::fs::create_dir(&project).unwrap();
        FsStore::init_git(&linked, &StoreMetadata::new("HS")).unwrap();
        let path = root.path().join("checkouts.json");
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&path);
        registry
            .register(&project, None, None, vec![linked.clone()])
            .unwrap();
        let mut file: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        file["checkouts"][0]
            .as_object_mut()
            .unwrap()
            .remove("store_instance_ids");
        std::fs::write(&path, serde_json::to_vec_pretty(&file).unwrap()).unwrap();
        std::fs::rename(&linked, root.path().join("original.hs2")).unwrap();
        FsStore::init_git(&linked, &StoreMetadata::new("HS")).unwrap();

        assert!(
            discover_launch_sources(&project, &registry)
                .unwrap_err()
                .to_string()
                .contains("no recorded identity")
        );
        assert!(registry.list().unwrap()[0].store_instance_ids.is_empty());
    }
}

#[cfg(test)]
mod launch_session_tests {
    #[cfg(unix)]
    use super::exit_code_of;
    use super::launch_worker_id;

    #[test]
    fn a_launch_worker_id_is_the_tool_and_a_short_lowercase_suffix() {
        let nonce = ulid::Ulid::from_string("01M3MJ5K6YNV7HKC509KSKWTVG").unwrap();
        assert_eq!(launch_worker_id("claude", &nonce), "claude-9kskwtvg");
    }

    #[cfg(unix)]
    #[test]
    fn a_wrapper_reports_its_childs_exit_code_or_signal() {
        let status = |script: &str| {
            std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .status()
                .unwrap()
        };
        assert_eq!(exit_code_of(status("exit 0")), 0);
        assert_eq!(exit_code_of(status("exit 7")), 7);
        assert_eq!(exit_code_of(status("kill -TERM $$")), 128 + 15);
    }
}

#[cfg(test)]
mod import_store_tests {
    use super::*;

    fn export_file(dir: &Path) -> PathBuf {
        let path = dir.join("export.json");
        std::fs::write(
            &path,
            r#"{"exportVersion":1,"project":{"name":"Synthetic","ticketPrefix":"EXP"},
               "tickets":[{"ticket_number":"HS-1","title":"Synthetic ticket"}]}"#,
        )
        .unwrap();
        path
    }

    #[test]
    fn hs2_d0xkzs_initializes_only_an_absent_store_and_keeps_an_existing_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let export = export_file(dir.path());
        let fresh = dir.path().join("fresh.hs2");
        run_import(&fresh, &export, "HS").unwrap();
        assert_eq!(
            FsStore::open(&fresh)
                .unwrap()
                .metadata()
                .unwrap()
                .ticket_prefix,
            "EXP"
        );

        let existing = dir.path().join("existing.hs2");
        init_store(&existing, &StoreMetadata::new("KEEP")).unwrap();
        let before = std::fs::read(existing.join(hotsheet_ticketing::STORE_METADATA_FILE)).unwrap();
        run_import(&existing, &export, "HS").unwrap();
        assert_eq!(
            std::fs::read(existing.join(hotsheet_ticketing::STORE_METADATA_FILE)).unwrap(),
            before
        );
    }

    #[cfg(unix)]
    #[test]
    fn hs2_d0xkzs_a_dangling_metadata_link_fails_without_re_initializing() {
        let dir = tempfile::tempdir().unwrap();
        let export = export_file(dir.path());
        let store = dir.path().join("store.hs2");
        init_store(&store, &StoreMetadata::new("KEEP")).unwrap();
        let metadata = store.join(hotsheet_ticketing::STORE_METADATA_FILE);
        // The metadata lives on a volume that is not mounted right now.
        let target = dir.path().join("unmounted/hotsheet-store.json");
        std::fs::remove_file(&metadata).unwrap();
        std::os::unix::fs::symlink(&target, &metadata).unwrap();

        let error = format!("{:#}", run_import(&store, &export, "HS").unwrap_err());
        assert!(error.contains("refusing to re-initialize"), "{error}");
        assert_eq!(std::fs::read_link(&metadata).unwrap(), target);
        assert!(!target.exists());
        assert!(!store.join("tickets").read_dir().unwrap().any(|_| true));
    }

    #[cfg(unix)]
    #[test]
    fn hs2_d0xkzs_an_unreadable_metadata_target_stays_byte_identical() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let export = export_file(dir.path());
        let store = dir.path().join("store.hs2");
        init_store(&store, &StoreMetadata::new("KEEP")).unwrap();
        let metadata = store.join(hotsheet_ticketing::STORE_METADATA_FILE);
        let locked = dir.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        let target = locked.join("hotsheet-store.json");
        std::fs::rename(&metadata, &target).unwrap();
        std::os::unix::fs::symlink(&target, &metadata).unwrap();
        let before = std::fs::read(&target).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let enforced = std::fs::metadata(&metadata).is_err();
        let result = run_import(&store, &export, "HS");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        if !enforced {
            // Running with permission checks disabled (root): the store opens normally.
            return;
        }
        let error = format!("{:#}", result.unwrap_err());
        assert!(error.contains("refusing to re-initialize"), "{error}");
        assert_eq!(std::fs::read_link(&metadata).unwrap(), target);
        assert_eq!(std::fs::read(&target).unwrap(), before);
    }
}
