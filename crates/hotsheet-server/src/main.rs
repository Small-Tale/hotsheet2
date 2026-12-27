//! `hotsheet-server` — the always-on HTTP + WebSocket service over the core
//! (`docs/04` §4.3). v1: Tier 0 (loopback + shared secret). Detached lifecycle /
//! auto-start (HS2-59), mTLS (Tier 1), the watcher, and terminals are separate.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use hotsheet_index::Index;
use hotsheet_model::Timestamp;
use hotsheet_server::bundled_ticket_sources::{
    DESKTOP_AI_DRIVES_ENV, DESKTOP_CLAIM_BACKENDS_ENV, DESKTOP_NOTIFIERS_ENV,
    DESKTOP_TICKET_SOURCES_ENV, installed_ai_drive_root, installed_claim_backend_root,
    installed_notifier_root, installed_root,
};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::FsStore;
use time::OffsetDateTime;
use tokio::net::TcpListener;
use ulid::Ulid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
enum RemoteTransportMode {
    Http,
    Https,
    Mtls,
}

fn listener_mode(
    addr: SocketAddr,
    requested: Option<RemoteTransportMode>,
) -> Option<RemoteTransportMode> {
    requested.or_else(|| (!addr.ip().is_loopback()).then_some(RemoteTransportMode::Mtls))
}

#[derive(Parser)]
#[command(
    name = "hotsheet-server",
    version,
    about = "Hot Sheet 2 server (HTTP + WS)"
)]
struct Cli {
    /// The store directory to serve.
    #[arg(short = 'C', long = "path", default_value = ".")]
    path: PathBuf,
    /// Address to bind. Off-loopback defaults to mTLS; use port 0 for an ephemeral port.
    #[arg(long, default_value = "127.0.0.1:8787")]
    bind: String,
    /// Explicit remote listener transport. Off-loopback binds without this flag retain legacy mTLS.
    /// HTTP is permitted only when selected deliberately.
    #[arg(long, value_enum, conflicts_with = "stop")]
    remote_transport: Option<RemoteTransportMode>,
    /// Loopback address of the plain-HTTP listener this machine's own CLI, hooks and sessions
    /// use beside a remote listener (HS2-QPJQ7A). Port 0 picks a free port; it must be a
    /// loopback address. Ignored without a remote listener, where `--bind` is already local.
    #[arg(long, default_value = "127.0.0.1:0", conflicts_with = "stop")]
    local_bind: String,
    /// Shared secret required on `X-Hotsheet-Secret` (generated + printed if omitted).
    #[arg(long)]
    secret: Option<hotsheet_sync::secret::SecretString>,
    /// Index database file (default: ${HOTSHEET_HOME:-~/.hotsheet2}/index/<store-hash>.v<schema>.sqlite).
    #[arg(long)]
    index: Option<PathBuf>,
    /// Stop the running server for this store (explicit shutdown), then exit. A server
    /// launched by the pinned production host is refused unless --force (HS2-9AWEX5).
    #[arg(long)]
    stop: bool,

    /// With --stop, also stop a server owned by the pinned production host
    /// (`local-host-snapshot`). For deliberate relaunches such as `npm run prod:rebuild`.
    #[arg(long, requires = "stop")]
    force: bool,

    /// Print this binary's build/source revision status as JSON, without opening a store.
    #[arg(long)]
    revision_status: bool,

    /// Print only this binary's embedded build revision as JSON, without hashing the
    /// source tree (HS2-7JGDCC).
    #[arg(long, conflicts_with = "revision_status")]
    build_revision: bool,

    /// Report isolated fixture support without opening a store or credential backend.
    #[arg(long, hide = true)]
    test_fixture_capabilities: bool,

    /// Who is launching this server (`cli`, `dev-bridge`, `stable-dev`,
    /// `local-host-snapshot`, or any label). Recorded in every instance registration and
    /// reported by `/health` so `hotsheet-cli serve --list` can show which host owns the
    /// machine server (HS2-GWFEAA). Falls back to `HOTSHEET_SERVER_LAUNCHER`.
    #[arg(long, value_name = "LABEL")]
    launcher: Option<String>,

    /// With --stop, also kill every terminal retained by this project's detached broker.
    #[arg(long, requires = "stop")]
    kill_all_terminals: bool,

    /// Deprecated compatibility flag; detached terminal hosting is now the default.
    #[arg(long, hide = true)]
    terminal_broker: bool,

    /// Host terminals in this server process instead of the default detached broker.
    #[arg(long, conflicts_with = "terminal_broker")]
    no_terminal_broker: bool,

    /// Internal detached-broker socket used when no sibling broker binary is installed.
    #[arg(
        long,
        hide = true,
        value_name = "SOCKET",
        requires = "terminal_broker_project"
    )]
    terminal_broker_process: Option<PathBuf>,
    /// Internal detached-broker project identity.
    #[arg(
        long,
        hide = true,
        value_name = "PROJECT",
        requires = "terminal_broker_process"
    )]
    terminal_broker_project: Option<String>,

    /// Internal: run the per-user terminal launch relay on this socket (HS2-HYF56Y). launchd
    /// starts it from the relay LaunchAgent that `hotsheet-cli terminal-relay install` loads.
    #[arg(
        long,
        hide = true,
        value_name = "SOCKET",
        conflicts_with = "terminal_broker_process"
    )]
    terminal_launch_relay: Option<PathBuf>,

    /// **Opt-in** distributed driving loop (HS2-1TY7GC): spawn this AI tool (plugin id,
    /// e.g. `codex`) on each self-claimed ticket across hosted stores that have a git
    /// remote. Omitted → the loop is off (the default; the server never drives a tool
    /// unless asked, like the live-tool test tier).
    #[arg(long, value_name = "TOOL")]
    drive_tool: Option<String>,
    /// Max tickets the driving loop runs sequentially per pass across hosted stores (default 1).
    #[arg(long, default_value_t = 1)]
    drive_workers: usize,
    /// Claim lease length for driven tickets, in minutes (default 30).
    #[arg(long, default_value_t = 30)]
    drive_lease_min: i64,
    /// Worker id recorded on claims (default: the store's git email, else `server`).
    #[arg(long)]
    drive_worker: Option<String>,

    /// How long a graceful stop waits for open connections before forcing exit, in
    /// milliseconds (HS2-W1KJR4). Hidden: tests shorten or lengthen it.
    #[arg(long, hide = true, default_value_t = DEFAULT_SHUTDOWN_DRAIN_MS)]
    shutdown_drain_ms: u64,

    /// Deadline for one AI-tool discovery probe (`--version` or a model catalog), in
    /// milliseconds; a probe that misses it is killed (HS2-BH3M53). Hidden: tests shorten it.
    #[arg(long, hide = true)]
    ai_probe_timeout_ms: Option<u64>,

    /// Stop gracefully when stdin reaches EOF (HS2-VQ8ZWT). For test harnesses and other
    /// supervisors that own this process: they keep a **pipe** on stdin, so when they die
    /// for any reason (even SIGKILL) the kernel closes it and the server cannot outlive
    /// them. Never set for detached launches, which must outlive their client; and never
    /// with stdin on `/dev/null`, which reads EOF at once.
    #[arg(long, hide = true)]
    exit_on_stdin_eof: bool,
}

/// Default bounded drain for a graceful stop (HS2-W1KJR4).
const DEFAULT_SHUTDOWN_DRAIN_MS: u64 = 5_000;

#[tokio::main]
async fn main() -> Result<()> {
    // HS2-RSRATT: time each startup step up to the listener's bind.
    let mut startup = hotsheet_server::startup_timing::StartupSteps::start();
    // HS2-45SNE9: drive Claude-channel and app-server tools in process when no approved
    // ai_drive package takes the turn (the FDNC72 native fallback), and read their model
    // catalogs.
    hotsheet_ai_drive::install();
    // HS2-THVXSE (HS2-W42KWS): a terminal launched through a session-push supervisor runs
    // this executable with the supervisor's flag; the registry runs it instead of the server.
    if let Some(supervised) =
        hotsheet_aitools::session_push::run_supervisor(std::env::args_os().skip(1))
    {
        return supervised;
    }
    let cli = Cli::parse();
    // HS2-JS6WAG: take the stdin lifeline before anything can start a child, so no child
    // (the terminal broker, sync, automation, configured commands, `git`) ever inherits it.
    let lifeline = cli.exit_on_stdin_eof.then(take_stdin_lifeline);
    // HS2-PT5ZYX: list and deliver the first-party notifiers, in process when no approved
    // `notifiers` package takes the delivery (the docs/32 §32.6.1 native fallback).
    hotsheet_notifiers::install();
    // HS2-4B8S1X: run v1 claim backends in process when the packaged `claim-backends`
    // bridge does not take an operation (the HS2-EPAEFN native fallback).
    hotsheet_claim_backends::install();
    // HS2-9TV6A2: hosted stores register the installed `hotsheet-cli merge-driver` as their
    // semantic ticket merge driver before any sync integrates.
    if let Ok(program) = hotsheet_aitools::launch_safety::hotsheet_cli() {
        hotsheet_ticketing::merge_driver::set_program(program);
    }
    let isolated_vault = hotsheet_aitools::test_permission_vault_available();
    if cli.test_fixture_capabilities {
        println!(
            "{}",
            serde_json::json!({
                "isolated_permission_vault": isolated_vault,
                "isolated_native_credentials": hotsheet_ticketing::secrets::test_credentials_available(),
            })
        );
        return Ok(());
    }
    if cli.build_revision {
        let monitor = hotsheet_server::source_revision::SourceRevisionMonitor::current_build();
        println!(
            "{}",
            serde_json::json!({ "build_revision": monitor.build_revision() })
        );
        return Ok(());
    }
    // HS2-B14HYW: stop/revision subprocesses can inherit the local host's "host"
    // sentinel. Only startup consumes an owner PID; control commands keep their
    // existing behavior without weakening the guard before any server/broker startup.
    let test_owner = if cli.revision_status || (cli.stop && cli.terminal_broker_process.is_none()) {
        None
    } else {
        test_owner_pid()?
    };
    ensure_fixture_capability(test_owner.is_some(), isolated_vault)?;
    // HS2-69PZNK: a test-run server refuses host launchers (open, reveal, diff tool), so a
    // spec that calls this port directly cannot act on the developer machine. Only this
    // process environment sets it, never request content; production never does.
    if hotsheet_server::host_launch_guard::test_run_marked_from_env() {
        hotsheet_server::host_launch_guard::refuse_host_launchers();
    }
    // HS2-R8S894: real-server integration binaries opt into the test vault;
    // the CLI migration subprocess keeps the OS credential store.
    hotsheet_aitools::enable_test_permission_vault();
    init_logging();
    hotsheet_aitools::probe::configure_process_journal(hotsheet_plugins::hotsheet_home());

    if cli.revision_status {
        let status =
            hotsheet_server::source_revision::SourceRevisionMonitor::current_build().status();
        println!(
            "{}",
            serde_json::json!({
                "build_revision": status.build_revision,
                "source_revision": status.source_revision,
                "source_stale": status.source_stale,
                "source_unavailable_reason": status.source_unavailable_reason,
            })
        );
        return Ok(());
    }

    if let Some(socket) = cli.terminal_broker_process.as_ref() {
        let project = cli.terminal_broker_project.clone().unwrap_or_default();
        return Ok(hotsheet_terminals::broker::run_broker_entrypoint(socket, project).await?);
    }

    if let Some(socket) = cli.terminal_launch_relay.as_ref() {
        #[cfg(unix)]
        return Ok(hotsheet_server::terminal_broker::run_launch_relay(socket).await?);
        #[cfg(not(unix))]
        anyhow::bail!(
            "the terminal launch relay is macOS-only; {} was not started",
            socket.display()
        );
    }

    // Explicit shutdown (HS2-59): signal the running server for this store and exit.
    if cli.stop {
        use hotsheet_server::lifecycle::{StopDecision, pinned_stop_refusal, request_stop};
        let stopped = match request_stop(&cli.path, cli.force) {
            StopDecision::RefusePinned(running) => {
                // Refuse before any terminal cleanup: the owner keeps its server and terminals.
                anyhow::bail!("{}", pinned_stop_refusal(&running, &cli.path));
            }
            StopDecision::Stop(running) => {
                println!("stopped the running server for {}", cli.path.display());
                if !cli.force
                    && hotsheet_server::lifecycle::is_pinned_launcher(running.launcher.as_deref())
                {
                    // HS2-FDTZX3: its pinned host no longer holds a live lease.
                    println!("  its pinned production host is no longer running");
                }
                println!(
                    "  pid={} launcher={} build={}",
                    running.pid,
                    running.launcher.as_deref().unwrap_or("unknown"),
                    running.build_revision.as_deref().unwrap_or("unknown")
                );
                true
            }
            StopDecision::NotRunning => {
                println!("no running server found for {}", cli.path.display());
                false
            }
        };
        if cli.kill_all_terminals {
            if stopped {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while hotsheet_server::lifecycle::find_instance(&cli.path).is_some()
                    && std::time::Instant::now() < deadline
                {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                if hotsheet_server::lifecycle::find_instance(&cli.path).is_some() {
                    anyhow::bail!(
                        "server did not stop before terminal cleanup; retained terminals were preserved"
                    );
                }
            }
            let count = match hotsheet_server::terminal_broker::TerminalBroker::discover(&cli.path)
            {
                Some(broker) => broker.kill_all().await?,
                None => 0,
            };
            println!(
                "killed {count} retained terminal(s) for {}",
                cli.path.display()
            );
        }
        return Ok(());
    }

    // Join-don't-collide (HS2-59): if a server is already serving this store, print how to
    // attach and exit instead of starting a duplicate.
    if let Some(existing) = hotsheet_server::lifecycle::find_instance(&cli.path) {
        println!(
            "a server is already serving {} at {} (pid {})",
            cli.path.display(),
            existing.url,
            existing.pid
        );
        if existing.url.starts_with("http://127.0.0.1:")
            || existing.url.starts_with("http://[::1]:")
        {
            println!("secret: {}", existing.secret.expose());
        }
        return Ok(());
    }

    // Claim the machine server before store initialization. Startup can read permission
    // vaults and provider credentials; losing launchers must not open Keychain items.
    let writer_lock = hotsheet_server::lifecycle::acquire_writer_lock(&cli.path)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    // HS2-726EXJ: the primary store is the machine bootstrap anchor (metadata-only by
    // contract) or a ticket source the operator served directly, which must be an owned
    // or designated Git store.
    let store = FsStore::open_admitted(
        &cli.path,
        hotsheet_ticketing::store_git::StoreRole::of(&cli.path),
    )?;

    let addr: SocketAddr = cli
        .bind
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid --bind '{}' (want IP:port)", cli.bind))?;
    // A wildcard/non-loopback bind still defaults to its old mTLS contract. Plain HTTP and
    // server-certificate-only HTTPS require an explicit choice (HS2-W4JJJE).
    let mode = listener_mode(addr, cli.remote_transport);
    let tls_config = match mode {
        None | Some(RemoteTransportMode::Http) => None,
        Some(mode) => {
            let paths = hotsheet_tls::Paths::for_store(&cli.path);
            let config = match mode {
                RemoteTransportMode::Https => {
                    hotsheet_server::tls::build_https_server_config(&paths)
                }
                RemoteTransportMode::Mtls => hotsheet_server::tls::build_server_config(&paths),
                RemoteTransportMode::Http => unreachable!(),
            }
            .map_err(|e| {
                anyhow::anyhow!("{mode:?} listener {addr} needs `hotsheet-cli cert init`: {e}")
            })?;
            Some((
                config,
                (mode == RemoteTransportMode::Mtls).then(|| paths.acl()),
            ))
        }
    };
    let scheme = if tls_config.is_some() {
        "https"
    } else {
        "http"
    };
    let local_addr = local_listener_addr(mode, &cli.local_bind)?;

    let secret = cli.secret.map_or_else(
        || Ulid::new().to_string(),
        hotsheet_sync::secret::SecretString::into_inner,
    );

    // File-backed index, restored from disk + reconciled with the current files.
    let index_path = match cli.index {
        Some(path) => path,
        None => default_index_path(&store)?,
    };
    let index = Index::open_reconciled(&index_path, &store)?;
    println!("index: {}", index_path.display());
    prune_stale_indexes();
    prune_abandoned_checkouts(store.root());
    // A real run persists the indexes of any POST /stores-registered store too.
    let permission_rules_path = hotsheet_server::multistore::permission_rules_path_for(&store)?;
    let store_id = hotsheet_server::multistore::store_url_id(&store);
    let drive_root = hotsheet_plugins::hotsheet_home()
        .join("drive")
        .join(&store_id);
    let mut state = AppState::with_index(store, secret.clone(), index)
        .with_persistent_registered_indexes()
        .with_permission_rules_deferred(permission_rules_path)
        .with_client_drive_persistence(drive_root.join("sessions.json"), drive_root.join("homes"))?
        .with_machine_remote_auth()?;
    let bundled_root = std::env::current_exe()
        .ok()
        .and_then(|executable| installed_root(&executable))
        .or_else(|| std::env::var_os(DESKTOP_TICKET_SOURCES_ENV).map(PathBuf::from));
    if let Some(root) = bundled_root {
        match state.register_bundled_ticket_sources(&root) {
            Ok(()) => tracing::info!("registered bundled ticket-source manifests"),
            Err(error) => tracing::warn!(%error, "bundled ticket-source discovery unavailable"),
        }
    }
    // HS2-FDNC72: the packaged ai_drive plugin, discovered the same way and approved the
    // same way. Without one, every driven turn keeps the native in-process drive.
    let ai_drive_root = std::env::current_exe()
        .ok()
        .and_then(|executable| installed_ai_drive_root(&executable))
        .or_else(|| std::env::var_os(DESKTOP_AI_DRIVES_ENV).map(PathBuf::from));
    if let Some(root) = ai_drive_root {
        match state.register_bundled_ai_drive(&root) {
            Ok(()) => tracing::info!("registered the packaged ai_drive manifest"),
            Err(error) => tracing::warn!(%error, "packaged ai_drive discovery unavailable"),
        }
    }
    // HS2-4JVJEV: the packaged notifiers, discovered and approved the same way. Without an
    // approved package every built-in notifier keeps delivering in process.
    let notifier_root = std::env::current_exe()
        .ok()
        .and_then(|executable| installed_notifier_root(&executable))
        .or_else(|| std::env::var_os(DESKTOP_NOTIFIERS_ENV).map(PathBuf::from));
    if let Some(root) = notifier_root {
        match state.register_bundled_notifiers(&root) {
            Ok(()) => tracing::info!("registered the packaged notifiers manifest"),
            Err(error) => tracing::warn!(%error, "packaged notifiers discovery unavailable"),
        }
    }
    // HS2-EPAEFN: the packaged claim-backends bridge, discovered and approved the same way.
    // Without an approved package every external claim backend keeps running in process.
    let claim_backend_root = std::env::current_exe()
        .ok()
        .and_then(|executable| installed_claim_backend_root(&executable))
        .or_else(|| std::env::var_os(DESKTOP_CLAIM_BACKENDS_ENV).map(PathBuf::from));
    if let Some(root) = claim_backend_root {
        match state.register_bundled_claim_backends(&root) {
            Ok(()) => tracing::info!("registered the packaged claim-backends manifest"),
            Err(error) => {
                tracing::warn!(%error, "packaged claim-backends discovery unavailable");
            }
        }
    }
    if let Some(auth) = state.remote_auth() {
        let migration = auth.migration();
        if !migration.merged.is_empty() {
            println!(
                "remote auth: merged {} per-store catalog(s) into {}",
                migration.merged.len(),
                auth.path().display()
            );
        }
    }
    if mode.is_some() {
        state = state.with_remote_listener();
    }
    if std::env::var("HOTSHEET_JIRA_WRITE_BEHIND").as_deref() == Ok("1") {
        let outbox_path = hotsheet_plugins::hotsheet_home()
            .join("outbox")
            .join(format!("{store_id}.sqlite"));
        state = state.with_jira_outbox(outbox_path, 1_000)?;
    }
    let claim_ledger_path = hotsheet_plugins::hotsheet_home()
        .join("advisory_claims")
        .join("provisional.sqlite");
    state = state.with_advisory_claim_ledger(claim_ledger_path)?;
    // HS2-YWN8JT: a real-server test's admission does not depend on the test machine's
    // load. Only a build with the test vault honors the switch.
    if isolated_vault
        && std::env::var(hotsheet_server::ROOMY_CAPACITY_ENV).is_ok_and(|value| value == "1")
    {
        // HS2-ZRPZJJ: a browser test may name tools the roomy machine reports signed out.
        let signed_out = std::env::var(hotsheet_server::SIGNED_OUT_TOOLS_ENV)
            .map(|tools| {
                tools
                    .split(',')
                    .map(str::trim)
                    .filter(|tool| !tool.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        state = state.with_capacity_source(Box::new(hotsheet_server::RoomyFixtureCapacity {
            signed_out,
        }));
    }

    // Detached terminal hosting is the default: normal server stops/restarts disconnect from
    // the broker without killing its PTYs. `--no-terminal-broker` is an explicit diagnostic
    // escape hatch for environments where the sibling broker binary cannot run.
    startup.step("store and state setup");
    if terminal_broker_enabled(cli.no_terminal_broker) {
        state = state.with_terminal_broker()?;
        println!("terminals: detached broker (survives restart)");
    } else if cfg!(not(unix)) {
        println!("terminals: in-process (detached broker unavailable on this platform)");
    }
    startup.step("terminal broker attach");

    // Auto-host any stores configured in ${HOTSHEET_HOME}/stores.json (HS2-87 discovery).
    let extra = state.host_configured_stores_deferred();
    if extra > 0 {
        println!("hosting {extra} configured store(s) from stores.json");
    }
    startup.step("configured stores");
    // HS2-XFDVE5: request OS credential approval before terminal recovery and
    // watchers. The dedicated thread may wait for a person without blocking
    // startup; durable permission rules remain fail-closed until it finishes.
    let _permission_rules_load = state.spawn_permission_rules_load();
    // HS2-5TE2TG: record deliveries journaled before this restart (the primary store included;
    // a configured store also reconciles as it is hosted).
    {
        let state = state.clone();
        tokio::task::spawn_blocking(move || state.reconcile_feedback_deliveries());
    }
    // Terminals that survived a restart in the broker get their session monitors back, so an
    // ended session still releases its claims (HS2-RXWXQ8).
    hotsheet_server::resume_broker_terminal_sessions(&state).await;
    startup.step("broker terminal session resume");
    // Names of terminals that did not survive (no broker, or a crashed broker) must not carry
    // over to a later terminal reusing the id (HS2-8A0FYR).
    let pruned = hotsheet_server::prune_orphaned_terminal_names(&state).await;
    if !pruned.is_empty() {
        println!("forgot {} saved name(s) of ended terminals", pruned.len());
    }
    startup.step("terminal name prune");
    // Chat drives do not survive a restart. Start cleanup before accepting a
    // reattach, but let the listener and unrelated requests proceed.
    let _orphaned_drive_cleanup = hotsheet_server::spawn_orphaned_drive_claim_cleanup(&state);

    // Keep the index fresh + broadcast external edits. Held for the run.
    let _watch = hotsheet_server::spawn_watcher(state.clone())?;
    startup.step("store watcher");
    state.start_job_watcher()?;
    startup.step("job watcher");
    let remote_changes = state.start_remote_change_hub();
    startup.step("remote-change hub");
    // Write each finished Job's result note on its spawning ticket (HS2-BDH12X). Held for
    // the run.
    let _job_results = hotsheet_server::job_results::spawn_job_results(state.clone());
    // Deliver matching bus events to configured notifier channels (HS2-R5HTZN).
    let _notify =
        hotsheet_server::notification_router::spawn_notification_router(state.clone()).await;
    startup.step("notification router");
    // Say ticket milestones (started with initial thoughts, questions, follow-ups, completion)
    // through the announcer's activity stream (HS2-G3HJZH). Held for the run.
    let _milestones =
        hotsheet_server::announcer_milestones::spawn_announcer_milestones(state.clone());
    // Group each new ungrouped ticket with the project's default AI tool when the project's
    // `auto_group_new_tickets` setting is on (HS2-FN018Q). Held for the run.
    let _auto_group = hotsheet_server::auto_group::spawn_auto_grouper(state.clone());
    // Run the project's automation rules on new tickets (HS2-RTPZFT). Held for the run.
    let _automation = hotsheet_server::automation::spawn_automation(state.clone());
    // Archive or trash completed AI command tickets whose command asks for it (HS2-27C161).
    let _command_cleanup = hotsheet_server::command_cleanup::spawn_command_cleanup(state.clone());

    // Commit group registry writes in the background, one commit per burst (HS2-9EGWC4).
    hotsheet_ticketing::groups::git_sync::enable_background();
    // Tell open clients when a registry's publication state changes (HS2-1CWD0H). Held for
    // the run.
    let _group_registry_sync = state.watch_group_registry_sync();
    let _milestone_registry_sync = state.watch_milestone_registry_sync();
    // Aggressively sync each hosted store with its git remote in the background (HS2-19
    // follow-up): interval + kick-on-write + backoff. Held for the run.
    let _sync = hotsheet_server::sync_loop::spawn_sync_loop(
        state.clone(),
        hotsheet_server::sync_loop::DEFAULT_INTERVAL,
    );
    let _jira_dispatch =
        hotsheet_server::provider_write_behind::spawn_jira_dispatch_loop(state.clone());

    startup.step("background loops");
    let listener = TcpListener::bind(addr).await?;
    startup.bound();
    let bound = listener.local_addr()?;
    let remote_url = format!("{scheme}://{bound}");
    // HS2-QPJQ7A: a remote listener (mTLS needs a client certificate on every handshake,
    // loopback included) is paired with a loopback plain-HTTP listener guarded by the
    // machine bearer: the Tier-0 local model. This machine's CLI, hooks, sync kicks and
    // the sessions it launches use that one; remote peers keep the remote listener.
    let local_listener =
        match local_addr {
            Some(local_addr) => Some(TcpListener::bind(local_addr).await.map_err(|e| {
                anyhow::anyhow!("could not bind the local listener {local_addr}: {e}")
            })?),
            None => None,
        };
    let url = match &local_listener {
        Some(local) => format!("http://{}", local.local_addr()?),
        None => remote_url.clone(),
    };
    if local_listener.is_some() {
        state.set_remote_listener_url(remote_url.clone());
    }
    state.set_terminal_server_url(url.clone());
    println!(
        "hotsheet-server listening on {remote_url} (store: {}){}",
        cli.path.display(),
        match mode {
            None => " [local HTTP]",
            Some(RemoteTransportMode::Http) => " [remote HTTP — paired session required]",
            Some(RemoteTransportMode::Https) => " [remote HTTPS — paired session required]",
            Some(RemoteTransportMode::Mtls) => " [remote mTLS — client cert required]",
        }
    );
    if mode.is_none() {
        println!("secret: {secret}");
    } else {
        println!("local clients: {url} (machine bearer; this machine's CLI, hooks and sessions)");
    }

    // Opt-in distributed driving loop (HS2-1TY7GC): spawn a real AI tool per self-claimed
    // ticket. Off unless `--drive-tool` is given. Spawned after bind so the driven tool's
    // permission hook gets the real server URL injected (HS2-XCTAHM). Held for the run.
    let _drive = if let Some(tool) = cli.drive_tool.clone() {
        use hotsheet_server::dist_work_loop::{
            DEFAULT_INTERVAL, DistWorkConfig, LiveDriveCtx, live_drive, spawn_dist_work_loop,
        };
        let worker = cli
            .drive_worker
            .clone()
            .or_else(|| git_email(&cli.path))
            .unwrap_or_else(|| "server".to_string());
        println!(
            "driving loop: tool={tool} worker={worker} max_in_flight={} lease={}min",
            cli.drive_workers, cli.drive_lease_min
        );
        let cfg = DistWorkConfig {
            enabled: true,
            worker,
            lease_minutes: cli.drive_lease_min,
            max_in_flight: cli.drive_workers,
            tool: tool.clone(),
            ..Default::default()
        };
        // Driven approvals block on the server's permission bridge, so a client answering
        // over POST /permissions steers the tool (HS2-Q1F6HV / HS2-YMR9HE); the server URL +
        // secret let a Claude permission hook reach that route-back (HS2-XCTAHM).
        let ctx = LiveDriveCtx {
            journal_home: Some(state.machine_home().to_path_buf()),
            permission_bridge: Some(state.permission_bridge()),
            drive_registry: Some(state.drive_registry()),
            server_env: Some((url.clone(), secret.clone())),
            activity_sink: Some({
                let state = state.clone();
                std::sync::Arc::new(move |store, event| {
                    if let Err(error) = state.record_activity(store, event) {
                        tracing::warn!(%error, "activity record failed");
                    }
                })
            }),
            turn_sink: Some({
                let state = state.clone();
                std::sync::Arc::new(move |store, connection, tool, ticket, turn_id, event| {
                    state.emit_turn_event(store, connection, ticket, turn_id, tool, event);
                })
            }),
            // A driven turn's usage moves its store's tokens per minute now (HS2-P37AH7).
            usage_sink: Some(hotsheet_server::dist_work_loop::live_state_usage_sink(
                &state,
            )),
            // A driven turn's typed limit failure limits its tool (HS2-86MK1Y).
            limit_sink: Some(hotsheet_server::dist_work_loop::live_state_limit_sink(
                &state,
            )),
            worker_sessions: Some(Default::default()),
            persistent_home_root: Some(drive_root.join("workers")),
            plugin_dirs: Some(state.plugin_dirs()),
            // HS2-FDNC72: the shared supervisor's packaged ai_drive, when registered.
            ai_drive: state.ai_drive_route(),
        };
        let drive = live_drive(cfg.tool.clone(), cfg.prompt.clone(), ctx);
        Some(spawn_dist_work_loop(
            state.clone(),
            cfg,
            DEFAULT_INTERVAL,
            drive,
        ))
    } else {
        None
    };

    // Install stop-signal handling before any instance file exists, so a stop that lands
    // during startup still runs the cleanup below instead of the default kill (HS2-W1KJR4).
    let force = spawn_signal_listener(state.clone());
    if let Some(lifeline) = lifeline {
        stop_on_stdin_eof(state.clone(), lifeline);
    }
    if let Some(owner_pid) = test_owner {
        stop_when_test_owner_exits(state.clone(), owner_pid);
    }

    // Register a discovery instance file for EVERY hosted store (the primary + any from
    // stores.json), all pointing at this one machine server — the topology-A reconciliation
    // (HS2-87): one server per machine, discoverable per project. Guards live in the state
    // and remove the files on graceful shutdown; a crash leaves stale files `find_instance`
    // ignores. Runtime `POST /stores` additions register themselves the same way.
    if let Some(ms) = cli.ai_probe_timeout_ms {
        hotsheet_aitools::probe::set_probe_timeout(std::time::Duration::from_millis(ms));
    }
    let started_at = Timestamp::from_datetime(OffsetDateTime::now_utc());
    state.set_launcher(
        cli.launcher
            .clone()
            .or_else(|| std::env::var("HOTSHEET_SERVER_LAUNCHER").ok())
            .filter(|label| !label.trim().is_empty())
            .unwrap_or_else(|| hotsheet_server::UNSPECIFIED_LAUNCHER.to_owned()),
    );
    state.publish_instances(url, started_at.as_str().to_string());
    // Warm the AI model catalog now, in the background, so the first client's startup path
    // finds it already discovered instead of paying the cold subprocess discovery inline
    // (HS2-MYDN7C / HS2-10R4VV). Never blocks serving.
    state.prewarm_ai_catalog();
    // Sample this host's health on a server-local cadence (HS2-DTAVQA).
    state.spawn_host_health_sampler();
    state.spawn_provider_usage();
    // Read configured API billing shares once; later reads are explicit (HS2-CAJY7Q).
    state.spawn_provider_billing();
    // Follow and reconcile orchestration runs left unfinished by the last run of this
    // server (HS2-WBREDM). Idle when there are none.
    state.spawn_run_recovery();
    // Follow the reported GitHub Actions runs the last run of this server left in flight
    // (HS2-CC7TCB). Idle when there are none.
    state.spawn_ci_follow_recovery();
    // Show orchestrator permission requests filed by a headless CLI without waiting
    // for a client read (HS2-E16FWJ). Idle when nothing is filed.
    state.spawn_permission_follower();
    // Tell clients when a hosted orchestrator session changes hands (HS2-DX1PQB).
    state.spawn_hosted_session_follower();
    // Show this machine's orchestration lines to viewers of its remote targets
    // (HS2-KB2Y51). Idle when no remote target is bound.
    state.spawn_target_line_push();
    state.spawn_milestone_gate_follower();
    // Start an owner's scheduling loop when a CLI process enables automatic placement
    // (HS2-PNCA93). Idle until the scheduler wake marker changes.
    state.spawn_scheduler_wake_follower();
    // Continue template applies once their permission is answered or the planner is
    // free (HS2-AMJNER). Idle when nothing waits.
    state.spawn_orchestration_automation();
    state.spawn_command_schedule_runner();

    // Explicit shutdown only (HS2-59), bounded (HS2-W1KJR4): the first SIGTERM / Ctrl-C (or
    // a quiescent restart) stops accepting and tells long waits to finish; open connections
    // then get `--shutdown-drain-ms` to complete. A deadline or a second signal forces the
    // stop. Either way the instance files and writer locks are released explicitly before
    // exit, because connection tasks and parked blocking work can outlive the listener.
    let stopping = state.clone();
    let stop_accepting = async move { stopping.stopping().await };
    let local_serve = local_listener.map(|listener| {
        let stopping = state.clone();
        axum::serve(
            listener,
            app(state.clone()).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move { stopping.stopping().await })
    });
    let remote_serve: std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> =
        match tls_config {
            // Tier 1: mutual TLS (manual acceptor that drains its tracked connections).
            Some((config, acl_file)) => Box::pin(hotsheet_server::tls::serve_tls_with_acl(
                listener,
                app(state.clone()),
                config,
                acl_file,
                stop_accepting,
            )),
            // Tier 0: plaintext loopback, with axum's per-connection graceful shutdown.
            None => {
                let serve = axum::serve(
                    listener,
                    app(state.clone()).into_make_service_with_connect_info::<SocketAddr>(),
                )
                .with_graceful_shutdown(stop_accepting);
                Box::pin(async move { Ok(serve.await?) })
            }
        };
    let serve = async move {
        match local_serve {
            Some(local) => {
                let local = async move { Ok::<(), anyhow::Error>(local.await?) };
                tokio::try_join!(remote_serve, local).map(|_| ())
            }
            None => remote_serve.await,
        }
    };
    let drain = std::time::Duration::from_millis(cli.shutdown_drain_ms);
    let outcome = drain_on_shutdown(serve, &state, drain, force).await;
    // A probe started during the drain must not outlive the process either (HS2-BH3M53).
    hotsheet_aitools::probe::stop_probes();
    state.stop_code_plugins();
    state.begin_stopping();
    match tokio::time::timeout(drain, remote_changes).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) => shutdown_log("shutdown: remote-change hub task failed"),
        Err(_) => shutdown_log("shutdown: remote-change hub still stopping after the drain"),
    }
    // Orchestration loops, timers and followers end before the store is released
    // (HS2-H1CSSN); a step still in flight after the grace does nothing more.
    let orchestration = state
        .shutdown_orchestration(hotsheet_server::orchestration_tasks::ORCHESTRATION_SHUTDOWN_GRACE)
        .await;
    if !orchestration.is_complete() {
        shutdown_log(&format!(
            "shutdown: orchestration work still running after the grace: {} loops, {} threads",
            orchestration.loops_outstanding, orchestration.threads.outstanding
        ));
    }
    // Owned program Jobs stop their process trees and settle their feed and outcome
    // before the host disappears (HS2-YT619Z).
    if !state.wait_for_program_jobs(std::time::Duration::from_secs(3)) {
        shutdown_log("shutdown: program Jobs still stopping after the grace");
    }
    // Land every queued background autocommit before releasing the store (HS2-0DH8ZS).
    hotsheet_ticketing::flush_background_commits();
    // And every queued group registry commit (HS2-9EGWC4).
    hotsheet_ticketing::groups::git_sync::flush_background();
    // A write's worklist refresh runs after its response (HS2-Z99TJN); land the last one.
    if !state.wait_for_worklists(std::time::Duration::from_secs(2)) {
        shutdown_log("shutdown: worklist refresh still running after the grace");
    }
    state.release_instances();
    drop(writer_lock);
    match outcome {
        DrainOutcome::Drained(result) => {
            // Background blocking work (catalog discovery, a parked driven-tool approval)
            // would otherwise keep the runtime from dropping; bound that too.
            exit_after(drain);
            result
        }
        DrainOutcome::Forced(reason) => {
            shutdown_log(&format!(
                "shutdown: {reason}; forcing exit with connections still open"
            ));
            std::process::exit(0);
        }
    }
}

/// HS2-QPJQ7A: the loopback address of the local listener that accompanies a remote
/// listener, or `None` when the only listener is already the local Tier-0 one.
fn local_listener_addr(
    mode: Option<RemoteTransportMode>,
    local_bind: &str,
) -> Result<Option<SocketAddr>> {
    if mode.is_none() {
        return Ok(None);
    }
    let addr: SocketAddr = local_bind
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid --local-bind '{local_bind}' (want IP:port)"))?;
    anyhow::ensure!(
        addr.ip().is_loopback(),
        "--local-bind must be a loopback address: it accepts the machine bearer without a \
         client certificate"
    );
    Ok(Some(addr))
}

/// HS2-B14HYW: a fixture-owned default artifact must fail before native credentials
/// or stores are opened. The owner environment is a refusal condition, never a bypass.
fn ensure_fixture_capability(test_owned: bool, isolated_vault: bool) -> Result<()> {
    anyhow::ensure!(
        !test_owned || isolated_vault,
        "fixture-owned server requires isolated permission-vault support; rebuild once with \
         `cargo build -p hotsheet-server -p hotsheet-cli --bins --features hotsheet-aitools/test-permission-vault`"
    );
    Ok(())
}

fn terminal_broker_enabled(no_terminal_broker: bool) -> bool {
    cfg!(unix) && !no_terminal_broker
}

/// How a shutdown drain ended.
#[derive(Debug)]
enum DrainOutcome {
    /// Serving ended on its own and every connection finished.
    Drained(Result<()>),
    /// The drain deadline passed or a second stop signal arrived.
    Forced(&'static str),
}

/// Run `serve` until the server starts stopping, then give it `deadline` to finish its open
/// connections, cut short by a second stop signal on `force` (HS2-W1KJR4).
async fn drain_on_shutdown(
    serve: impl std::future::Future<Output = Result<()>>,
    state: &AppState,
    deadline: std::time::Duration,
    mut force: tokio::sync::mpsc::Receiver<()>,
) -> DrainOutcome {
    let mut serve = std::pin::pin!(serve);
    tokio::select! {
        result = &mut serve => return DrainOutcome::Drained(result),
        () = state.stopping() => {}
    }
    // Stop every AI-tool probe at once (HS2-BH3M53): a request waiting on discovery then
    // answers from the manifest fallback instead of holding the drain open, and no probe
    // child is orphaned by the exit.
    hotsheet_aitools::probe::stop_probes();
    tokio::select! {
        result = &mut serve => DrainOutcome::Drained(result),
        () = tokio::time::sleep(deadline) => DrainOutcome::Forced("drain deadline passed"),
        Some(()) = force.recv() => DrainOutcome::Forced("second stop signal"),
    }
}

/// Exit the process from a watchdog thread if `main` has not returned within `after`.
fn exit_after(after: std::time::Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        shutdown_log("shutdown: background work outlived the drain; exiting");
        std::process::exit(0);
    });
}

/// Turn stop signals into the shutdown sequence: the first SIGTERM / Ctrl-C (or a quiescent
/// restart request) begins stopping; any later signal is sent on the returned channel to
/// force the stop. Handlers are installed once, up front, so a repeat is never lost.
fn spawn_signal_listener(state: AppState) -> tokio::sync::mpsc::Receiver<()> {
    let (force_tx, force_rx) = tokio::sync::mpsc::channel(1);
    let mut signals = StopSignals::install();
    tokio::spawn(async move {
        tokio::select! {
            () = signals.next() => {},
            () = state.shutdown_requested() => {},
        }
        state.begin_stopping();
        signals.next().await;
        let _ = force_tx.send(()).await;
    });
    force_rx
}

/// Begin the bounded shutdown once stdin closes: the owning process exited (HS2-VQ8ZWT).
/// Input is discarded; only EOF (or a read error) matters. A blocking thread, not a timer.
fn stop_on_stdin_eof(state: AppState, mut stdin: Lifeline) {
    std::thread::spawn(move || {
        let mut buf = [0_u8; 1024];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        // Stop first: the owner that died usually held our stdout/stderr pipes too.
        state.begin_stopping();
        shutdown_log("shutdown: stdin closed (owner exited); stopping");
    });
}

/// The owner's stdin pipe, read only by the EOF watcher.
type Lifeline = Box<dyn std::io::Read + Send>;

/// The stdin the EOF watcher reads. On Unix that is the process stdin itself.
#[cfg(not(windows))]
fn take_stdin_lifeline() -> Lifeline {
    Box::new(std::io::stdin())
}

/// The stdin the EOF watcher reads, taken out of the process's standard handles (HS2-ME31D0).
///
/// The owner's stdin is a synchronous pipe, and the watcher keeps a read pending on it. Windows
/// serializes every operation on a synchronous file object, so a child that inherited that
/// stdin (every `git` the server runs, AI-tool probes) blocked in its C runtime start-up
/// querying the handle until the owner exited: Code Review stayed at "Finding ticket commits…"
/// and repository status never answered. The watcher now owns the original handle, made
/// non-inheritable, and the process stdin becomes `NUL`, which children inherit instead. If the
/// swap fails, the watcher reads stdin as before. HS2-JS6WAG: `main` takes it right after
/// parsing the arguments, before the server can start any child.
#[cfg(windows)]
fn take_stdin_lifeline() -> Lifeline {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, IntoRawHandle as _};
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, SetStdHandle};

    // SAFETY: querying a standard handle has no preconditions.
    let original = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if original.is_null() || original == INVALID_HANDLE_VALUE {
        return Box::new(std::io::stdin());
    }
    let Ok(nul) = std::fs::File::open("NUL") else {
        return Box::new(std::io::stdin());
    };
    // SAFETY: `nul` is a valid open handle; on success the process standard input refers to it,
    // so it is deliberately never closed below.
    if unsafe { SetStdHandle(STD_INPUT_HANDLE, nul.as_raw_handle()) } == 0 {
        return Box::new(std::io::stdin());
    }
    let _ = nul.into_raw_handle();
    // SAFETY: `original` is the valid stdin handle this process received. It is no longer a
    // standard handle, so the watcher's file is its only owner. Clearing inheritance keeps it
    // out of every child's handle table.
    unsafe {
        SetHandleInformation(original, HANDLE_FLAG_INHERIT, 0);
        Box::new(std::fs::File::from_raw_handle(original))
    }
}

/// Detached test bootstrap servers cannot use stdin ownership: the short-lived CLI
/// launcher closes its stdin before the test runner does (HS2-BNGHKM). Only fixtures
/// explicitly setting this variable get an owner; normal detached hosts remain persistent.
#[cfg(unix)]
fn test_owner_pid() -> Result<Option<i32>> {
    match std::env::var("HOTSHEET_TEST_SERVER_OWNER_PID") {
        Ok(value) => {
            let pid: i32 = value.parse()?;
            anyhow::ensure!(
                pid > 1 && pid != std::process::id() as i32,
                "invalid test server owner pid"
            );
            Ok(Some(pid))
        }
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(unix))]
fn test_owner_pid() -> Result<Option<i32>> {
    Ok(None)
}

#[cfg(unix)]
fn stop_when_test_owner_exits(state: AppState, owner_pid: i32) {
    std::thread::spawn(move || {
        loop {
            // A fixture's runner can be SIGKILLed, so Drop and signal handlers cannot help.
            // Check often enough that a reused PID is unlikely before the next observation.
            if !test_owner_alive(owner_pid) {
                state.begin_stopping();
                shutdown_log("shutdown: test server owner exited; stopping");
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    });
}

#[cfg(unix)]
fn test_owner_alive(owner_pid: i32) -> bool {
    (unsafe { libc::kill(owner_pid, 0) }) == 0
}

#[cfg(not(unix))]
fn stop_when_test_owner_exits(_state: AppState, _owner_pid: i32) {}

/// Install the stderr diagnostics subscriber (HS2-PD8NJ6). `RUST_LOG` overrides the
/// default `info` filter; stdout stays reserved for the startup contract lines.
///
/// HS2-R9AJW5: diagnostics are best effort. When the owner dies it usually takes the reader
/// of our stderr pipe with it, and every later event write fails with `EPIPE`. By default
/// `tracing-subscriber` reports that failure with `eprintln!`, which panics on the same dead
/// stderr; an event on the main thread during the shutdown sequence then exited 101 instead
/// of 0. Write failures are dropped instead, like [`shutdown_log`].
fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    // A second init (never expected in the binary) keeps the first subscriber.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .log_internal_errors(false)
        .try_init();
}

/// Best-effort shutdown diagnostic. Unlike `eprintln!`, never panics when stderr is a pipe
/// whose reader is gone, which is exactly the situation an owner-death stop runs in.
fn shutdown_log(message: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{message}");
}

/// Repeatable SIGTERM / SIGINT stream.
struct StopSignals {
    #[cfg(unix)]
    term: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    int: Option<tokio::signal::unix::Signal>,
}

impl StopSignals {
    fn install() -> Self {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Self {
                term: signal(SignalKind::terminate()).ok(),
                int: signal(SignalKind::interrupt()).ok(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }

    /// Resolve on the next stop signal.
    async fn next(&mut self) {
        #[cfg(unix)]
        {
            async fn recv(signal: Option<&mut tokio::signal::unix::Signal>) {
                match signal {
                    Some(signal) => {
                        signal.recv().await;
                    }
                    None => std::future::pending().await,
                }
            }
            tokio::select! {
                () = recv(self.term.as_mut()) => {},
                () = recv(self.int.as_mut()) => {},
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

/// The store's git `user.email`, if configured — the default worker id for the driving
/// loop (HS2-1TY7GC), matching how assignment identifies people (docs/10).
fn git_email(path: &std::path::Path) -> Option<String> {
    let out = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(path)
        .args(["config", "user.email"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let email = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!email.is_empty()).then_some(email)
}

/// `${HOTSHEET_HOME:-~/.hotsheet2}/index/<store-hash>.v<schema>.sqlite`, keyed by a hash of the store's path
/// (machine-local, gitignored, disposable — `docs/03` §3.2).
fn default_index_path(store: &FsStore) -> Result<PathBuf> {
    // HS2's own machine home (${HOTSHEET_HOME:-~/.hotsheet2}) — NOT ~/.hotsheet, which
    // a separately installed Hot Sheet 1 owns (HS2-104).
    Ok(hotsheet_index::default_index_path(
        &hotsheet_plugins::hotsheet_home(),
        store.root(),
    )?)
}

/// Remove index files that older schema generations left in the machine index dir and that
/// no running process still holds open (HS2-Y0PAEM). Best-effort: a failure is logged only.
fn prune_stale_indexes() {
    let dir = hotsheet_plugins::hotsheet_home().join("index");
    match hotsheet_index::prune_stale_index_files(&dir) {
        Ok(report) => {
            if let Some(summary) = report.summary() {
                println!("index: {summary}");
            }
        }
        Err(error) => tracing::warn!(%error, "index: could not prune stale index files"),
    }
}

/// Unregister abandoned temporary checkouts before any client lists projects
/// (HS2-HM0Y6X). Best-effort: a failure is logged only.
fn prune_abandoned_checkouts(store_root: &std::path::Path) {
    let checkouts = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    // HS2-1M8E9D, HS2-7QPJ05: this machine's one configuration only. The cleanup removes
    // records no checkout of *this* machine links, which must never reach another machine.
    let providers = match hotsheet_ticketing::ProviderConfigRegistry::for_store(store_root) {
        Ok(providers) => providers,
        Err(error) => {
            tracing::warn!(%error, "checkouts: could not open this machine's provider configuration");
            return;
        }
    };
    match hotsheet_ticketing::checkout_removal::prune_abandoned_temporary(
        &providers, &checkouts, false,
    ) {
        Ok(report) if !report.removed.is_empty() => println!(
            "checkouts: pruned {} abandoned temporary checkout(s)",
            report.removed.len()
        ),
        Ok(_) => {}
        Err(error) => {
            tracing::warn!(%error, "checkouts: could not prune abandoned temporary checkouts")
        }
    }
}

/// HS2-JS6WAG: no Windows child of an owned-stdin server holds its lifeline. Each test
/// replaces this process's standard input, so each runs in its own nextest process; the
/// handle inheritance they pin exists only on Windows.
#[cfg(all(test, windows))]
mod lifeline_tests {
    use std::io::{Read as _, Write as _};
    use std::os::windows::io::IntoRawHandle as _;
    use std::sync::mpsc;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, SetStdHandle};

    use super::take_stdin_lifeline;

    /// An owner's pipe as a server receives it: the read end is this process's inheritable
    /// standard input, owned from here on by the standard handle (the swap takes it). Returns
    /// the owner's write end.
    fn owned_stdin() -> std::io::PipeWriter {
        let (read, write) = std::io::pipe().unwrap();
        let read = read.into_raw_handle();
        // SAFETY: both calls take the live read handle just released from its owner.
        unsafe {
            assert_ne!(
                SetHandleInformation(read, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT),
                0
            );
            assert_ne!(SetStdHandle(STD_INPUT_HANDLE, read), 0);
        }
        write
    }

    /// A child that runs well past the test, spawned with the default (inherited) stdio.
    fn long_lived_child() -> std::process::Child {
        std::process::Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn hs2_js6wag_no_child_holds_the_lifeline() {
        let mut write = owned_stdin();
        let lifeline = take_stdin_lifeline();
        // SAFETY: querying a standard handle has no preconditions.
        let stdin = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        assert!(!stdin.is_null(), "the process keeps a standard input");

        let mut child = long_lived_child();
        // Closing the lifeline closes the last read handle unless the child inherited one.
        drop(lifeline);
        let error = write
            .write_all(b"x")
            .expect_err("a child still holds the lifeline's read end");
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "{error}");
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn hs2_js6wag_children_start_while_a_lifeline_read_is_pending() {
        let mut write = owned_stdin();
        let mut lifeline = take_stdin_lifeline();
        let (eof_tx, eof) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = [0_u8; 64];
            let mut total = 0;
            loop {
                match lifeline.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => total += read,
                }
            }
            let _ = eof_tx.send(total);
        });

        // A read is pending on the owner's pipe. Before HS2-ME31D0 a child that inherited it
        // (Git, MSYS `sh`) blocked in its runtime start-up for as long as the owner lived.
        let mut child = hotsheet_ticketing::git::command()
            .arg("--version")
            .stdin(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let (exited_tx, exited) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = exited_tx.send(child.wait().map(|status| status.success()).ok());
        });
        let exited = exited.recv_timeout(Duration::from_secs(30));
        if exited.is_err() {
            let _ = std::process::Command::new("taskkill")
                .args(["/F", "/PID", &pid.to_string()])
                .status();
        }
        assert_eq!(
            exited,
            Ok(Some(true)),
            "a child started while the lifeline read was pending did not finish"
        );

        // The watcher still sees the owner's bytes and then its exit.
        write.write_all(b"ping").unwrap();
        drop(write);
        assert_eq!(eof.recv_timeout(Duration::from_secs(30)), Ok(4));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_w4jjje_remote_transport_is_explicit_except_legacy_mtls() {
        let loopback: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let wildcard: SocketAddr = "0.0.0.0:0".parse().unwrap();
        assert_eq!(listener_mode(loopback, None), None);
        assert_eq!(
            listener_mode(wildcard, None),
            Some(RemoteTransportMode::Mtls)
        );
        for (label, mode) in [
            ("http", RemoteTransportMode::Http),
            ("https", RemoteTransportMode::Https),
            ("mtls", RemoteTransportMode::Mtls),
        ] {
            let cli = Cli::try_parse_from([
                "hotsheet-server",
                "--bind",
                "0.0.0.0:0",
                "--remote-transport",
                label,
            ])
            .unwrap();
            assert_eq!(listener_mode(wildcard, cli.remote_transport), Some(mode));
        }
        assert!(Cli::try_parse_from(["hotsheet-server", "--remote-transport", "invalid"]).is_err());
        assert!(
            Cli::try_parse_from(["hotsheet-server", "--local-bind", "127.0.0.1:0", "--stop"])
                .is_err()
        );
        assert!(
            Cli::try_parse_from(["hotsheet-server", "--remote-transport", "http", "--stop"])
                .is_err()
        );
    }

    /// HS2-N1JXBZ: `--secret` parses straight into `SecretString` (clap uses its
    /// `From<String>`), so the flag keeps its spelling and value.
    #[test]
    fn hs2_n1jxbz_secret_flag_parses_into_a_redacting_string() {
        let cli =
            Cli::try_parse_from(["hotsheet-server", "--secret", "synthetic-flag-secret"]).unwrap();
        let secret = cli.secret.unwrap();
        assert_eq!(secret.expose(), "synthetic-flag-secret");
        assert_eq!(format!("{secret:?}"), "<redacted>");
        let cli = Cli::try_parse_from(["hotsheet-server", "--secret=a=b c"]).unwrap();
        assert_eq!(cli.secret.unwrap().into_inner(), "a=b c");
        assert!(
            Cli::try_parse_from(["hotsheet-server"])
                .unwrap()
                .secret
                .is_none()
        );
    }

    #[test]
    fn hs2_b14hyw_fixture_owner_requires_isolated_artifact_without_changing_normal_hosts() {
        assert!(ensure_fixture_capability(false, false).is_ok());
        assert!(ensure_fixture_capability(false, true).is_ok());
        assert!(ensure_fixture_capability(true, true).is_ok());
        let error = ensure_fixture_capability(true, false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("requires isolated permission-vault support"));
        assert!(error.contains("--features hotsheet-aitools/test-permission-vault"));
        let cli = Cli::try_parse_from(["hotsheet-server", "--test-fixture-capabilities"]).unwrap();
        assert!(cli.test_fixture_capabilities);
    }

    #[test]
    fn hs2_2td7m7_detached_broker_is_unix_only_with_an_explicit_opt_out() {
        let default = Cli::try_parse_from(["hotsheet-server", "-C", "store"]).unwrap();
        assert_eq!(
            terminal_broker_enabled(default.no_terminal_broker),
            cfg!(unix)
        );
        let disabled =
            Cli::try_parse_from(["hotsheet-server", "-C", "store", "--no-terminal-broker"])
                .unwrap();
        assert!(!terminal_broker_enabled(disabled.no_terminal_broker));
    }

    #[test]
    fn owner_watchdog_and_drain_are_hidden_opt_ins_with_safe_defaults() {
        // HS2-VQ8ZWT / HS2-W1KJR4: a detached launch never watches stdin; the drain is bounded.
        let default = Cli::try_parse_from(["hotsheet-server", "-C", "store"]).unwrap();
        assert!(!default.exit_on_stdin_eof);
        assert_eq!(default.shutdown_drain_ms, DEFAULT_SHUTDOWN_DRAIN_MS);
        let owned = Cli::try_parse_from([
            "hotsheet-server",
            "--exit-on-stdin-eof",
            "--shutdown-drain-ms",
            "250",
        ])
        .unwrap();
        assert!(owned.exit_on_stdin_eof);
        assert_eq!(owned.shutdown_drain_ms, 250);
    }

    #[test]
    fn force_requires_an_explicit_server_stop() {
        assert!(Cli::try_parse_from(["hotsheet-server", "--force"]).is_err());
        let forced = Cli::try_parse_from(["hotsheet-server", "--stop", "--force"]).unwrap();
        assert!(forced.stop && forced.force);
        let plain = Cli::try_parse_from(["hotsheet-server", "--stop"]).unwrap();
        assert!(plain.stop && !plain.force);
    }

    #[test]
    fn kill_all_terminals_requires_an_explicit_server_stop() {
        assert!(Cli::try_parse_from(["hotsheet-server", "--kill-all-terminals"]).is_err());
        let stop =
            Cli::try_parse_from(["hotsheet-server", "--stop", "--kill-all-terminals"]).unwrap();
        assert!(stop.stop && stop.kill_all_terminals);
    }

    #[test]
    fn hs2_qpjq7a_a_remote_listener_gets_a_loopback_local_listener() {
        assert_eq!(local_listener_addr(None, "127.0.0.1:0").unwrap(), None);
        for mode in [
            RemoteTransportMode::Http,
            RemoteTransportMode::Https,
            RemoteTransportMode::Mtls,
        ] {
            assert_eq!(
                local_listener_addr(Some(mode), "127.0.0.1:0").unwrap(),
                Some("127.0.0.1:0".parse().unwrap())
            );
            assert_eq!(
                local_listener_addr(Some(mode), "[::1]:18790").unwrap(),
                Some("[::1]:18790".parse().unwrap())
            );
            // The local listener takes the machine bearer without a client certificate,
            // so it never opens off loopback.
            for refused in ["0.0.0.0:0", "192.0.2.10:8787", "not-an-address"] {
                assert!(
                    local_listener_addr(Some(mode), refused).is_err(),
                    "{refused}"
                );
            }
        }
        let cli = Cli::try_parse_from(["hotsheet-server"]).unwrap();
        assert_eq!(cli.local_bind, "127.0.0.1:0");
    }
}
