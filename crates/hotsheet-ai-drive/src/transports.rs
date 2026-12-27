//! The tool-specific drive transports this crate registers with the host (HS2-45SNE9):
//! Claude's stream-json channel and the Codex app-server. The plugin executable serves
//! them, and a host binary that links this crate drives them in process as the native
//! fallback (HS2-FDNC72).

use std::path::PathBuf;

use hotsheet_aitools::live::{PluginLaunch, permission_policy};
use hotsheet_aitools::tool_transport::{
    DriveTurn, LaunchHome, LaunchHomeRequest, LiveTurn, ToolTransport,
};
use hotsheet_aitools::{Drive, DriveCtx, LiveError, TurnDone};
use hotsheet_plugins::DriveSpec;

use crate::appserver::AppServerDrive;
use crate::claude::{
    ClaudeChannel, ClaudeChannelDrive, ClaudeStreamSpawnOptions, ClaudeStreamTransport,
};
use crate::codex::{
    CodexAppServer, StdioTransport, UdsWsTransport, codex_control_socket_path,
    ensure_codex_daemon_in,
};
use crate::codex_home::IsolatedCodexHome;

/// Register this crate's transports, session-push mechanisms (HS2-1EWG1G), billing clients
/// and status-line reader (HS2-RR7J5R), its session follows and account readings
/// (HS2-9ZZ01R), and its native activity vocabularies and probe scratch setting
/// (HS2-HSPDJM) so the host can drive, message, bill, follow, read and classify through
/// them. Idempotent.
pub fn install() {
    hotsheet_aitools::tool_transport::register(&ClaudeChannelTransport);
    hotsheet_aitools::tool_transport::register(&AppServerTransport);
    crate::session_push::register_mechanisms();
    crate::billing::register_clients();
    hotsheet_aitools::status_line::register(&crate::claude_status_line::ClaudeStatusLine);
    crate::session_follows::register();
    crate::session_conversations::register();
    hotsheet_aitools::account_readings::register(&crate::codex::CodexAccounts);
    crate::activity_sources::register();
    // HS2-Q6MEYE: Claude Code's own scratch root, kept inside a probe workspace.
    hotsheet_aitools::probe::register_scratch_env(crate::claude::CLAUDE_SCRATCH_ENV);
}

/// Persistent channel: a turn injected into a running `claude` stream-json session.
struct ClaudeChannelTransport;

impl ToolTransport for ClaudeChannelTransport {
    fn name(&self) -> &'static str {
        "claude-channel"
    }

    fn drive(&self, _spec: &DriveSpec) -> Box<dyn Drive> {
        // Uses the injected `ChannelClient`; `program`/`args` aren't its launch line.
        Box::new(ClaudeChannelDrive)
    }

    fn run(&self, turn: LiveTurn<'_>, drive: DriveTurn<'_>) -> Result<TurnDone, LiveError> {
        let LiveTurn {
            spec,
            trigger: t,
            control,
            spawner,
            process_context,
            ..
        } = turn;
        let program = spec.program.clone();
        let transport = ClaudeStreamTransport::spawn_with_context(
            &program,
            &t.cwd,
            ClaudeStreamSpawnOptions {
                resume: t.resume.as_deref(),
                mcp_config: t.mcp_config.as_deref(),
                permission_mode: t.permission_mode.as_deref(),
                model: t.model.as_deref(),
                effort: t.effort.as_deref(),
                env: &t.env,
            },
            process_context(hotsheet_process_journal::Purpose::AiChannel),
        )
        .map_err(|source| LiveError::Launch {
            program: program.clone(),
            source,
        })?;
        // One process per turn: drain it to exit so nothing runs unobserved (HS2-M5GN19).
        let channel = ClaudeChannel::connect_single_turn(transport);
        if t.resume.is_some() {
            channel.set_session_cost_baseline(t.session_cost_baseline_usd);
        }
        // Stop ends the process even while the turn waits for Claude (HS2-V0SWSM).
        if let Some(control) = control {
            channel.wake_on_interrupt(control);
        }
        let ctx = DriveCtx {
            cwd: t.cwd.clone(),
            model: t.model.clone(),
            effort: t.effort.clone(),
            spawner,
            env: t.env.clone(),
            app_server: None,
            channel: Some(&channel),
            acp: None,
        };
        drive(&ctx)
    }
}

/// Persistent daemon: a turn on a resumed Codex thread.
struct AppServerTransport;

impl ToolTransport for AppServerTransport {
    fn name(&self) -> &'static str {
        "app-server"
    }

    fn drive(&self, spec: &DriveSpec) -> Box<dyn Drive> {
        // The drive uses the injected `AppServerClient`; `program`/`args` aren't its launch
        // line, but `program` is the daemon prestart binary exposed via `Drive::service`.
        Box::new(AppServerDrive::with_daemon(spec.program.clone()))
    }

    fn run(&self, turn: LiveTurn<'_>, drive: DriveTurn<'_>) -> Result<TurnDone, LiveError> {
        let LiveTurn {
            spec,
            trigger: t,
            spawner,
            process_context,
            ..
        } = turn;
        let program = spec.program.clone();
        // Two shapes of the persistent app-server (docs/13 §13.5):
        //  - default: spawn `codex app-server` direct — one process for this connection;
        //  - shared_daemon: attach to the daemon for this connection's CODEX_HOME over a
        //    WebSocket, so many connections/turns reuse ONE codex instance (HS2-B7C66H).
        let app = if t.shared_daemon {
            connect_shared_daemon(&program, &t.env, t.plugin_launch.as_ref())?
        } else {
            let transport = StdioTransport::spawn_with_context(
                &program,
                &t.cwd,
                &t.env,
                process_context(hotsheet_process_journal::Purpose::AiAppServer),
            )
            .map_err(|source| LiveError::Launch {
                program: program.clone(),
                source,
            })?;
            CodexAppServer::connect(transport)
                .map_err(|e| LiveError::Connect(program.clone(), e.to_string()))?
        };
        // Attach the live permission bridge (if any): approvals now BLOCK the turn for a
        // human answering over the server route-back instead of auto-approving
        // (HS2-Q1F6HV). Without one, every approval is declined, never granted
        // (HS2-0G1FP6).
        // The chat's selected approval policy (HS2-NHRDMW); the sandbox stays
        // workspace-write whatever the policy.
        app.set_approval_policy(t.permission_mode.as_deref());
        if let Some(policy) = permission_policy(t) {
            app.set_permission_policy(policy);
        }
        let ctx = DriveCtx {
            cwd: t.cwd.clone(),
            model: t.model.clone(),
            effort: t.effort.clone(),
            spawner,
            env: t.env.clone(),
            app_server: Some(&app),
            channel: None,
            acp: None,
        };
        drive(&ctx)
    }

    /// Codex reads its MCP servers from `$CODEX_HOME`, so a project `--mcp-config` can't
    /// isolate it. Unless the caller pinned a `CODEX_HOME`, hand it a throwaway MCP-free
    /// home whose only server is the Hot Sheet shim (HS2-YRDQNX), so a bare `trigger codex`
    /// can't load the user's global MCP servers (e.g. an HS1 channel).
    fn launch_home(&self, request: LaunchHomeRequest<'_>) -> anyhow::Result<Option<LaunchHome>> {
        use anyhow::Context;
        let LaunchHomeRequest {
            tool,
            plugin,
            store,
            hotsheet_home,
            env,
            shared_daemon,
            persistent_home,
            source_home,
        } = request;
        if env.iter().any(|(k, _)| k == "CODEX_HOME") {
            return Ok(None);
        }
        let store_abs = hotsheet_sync::paths::canonicalize(store).with_context(|| {
            format!(
                "store path does not exist: {} (run `hotsheet-cli init` first)",
                store.display()
            )
        })?;
        let command = hotsheet_aitools::launch_safety::mcp_command(&plugin.manifest.mcp.command);
        let args = plugin.mcp_args(&store_abs.to_string_lossy());
        let source = source_home
            .map(PathBuf::from)
            .unwrap_or_else(hotsheet_sync::env_path::default_codex_home);
        let name = &plugin.manifest.mcp.server_name;
        // For the shared daemon, the home must be daemon-ready (packages symlinked, short
        // socket path); otherwise the plain isolated home is enough for a direct app-server.
        let home = if let Some(path) = persistent_home {
            let program = shared_daemon
                .then(|| plugin.manifest.drive.as_ref().map(|d| d.program.as_str()))
                .flatten();
            IsolatedCodexHome::create_persistent_for_daemon(
                path, &source, name, &command, &args, program,
            )?
        } else if shared_daemon {
            let program = plugin.manifest.drive.as_ref().map(|d| d.program.as_str());
            IsolatedCodexHome::create_for_daemon(
                &source,
                name,
                &command,
                &args,
                program.unwrap_or("codex"),
            )?
        } else {
            IsolatedCodexHome::create(&source, name, &command, &args)?
        };
        home.allow_linked_store_write(&store_abs)?;
        home.set_mcp_hotsheet_home(name, hotsheet_home, tool)?;
        Ok(Some(LaunchHome {
            env: vec![(
                "CODEX_HOME".to_string(),
                home.path().to_string_lossy().into_owned(),
            )],
            guard: Box::new(home),
        }))
    }

    /// Codex isolates its MCP servers via the launch home's `config.toml`, so it needs no
    /// project MCP setup.
    fn isolates_mcp(&self) -> bool {
        true
    }
}

/// Attach to the shared codex daemon for the `CODEX_HOME` in `env`: start it (idempotent)
/// and connect its WebSocket control socket. Requires `CODEX_HOME` to be set — the caller
/// (`hotsheet-cli`) points it at a **daemon-ready isolated home** so MCP isolation holds
/// while one instance is reused (HS2-B7C66H). In an `ai_drive` plugin, `launch` gives the
/// daemon start the host's environment and journal instead of the plugin's own
/// (HS2-MP8ZRQ).
fn connect_shared_daemon(
    program: &str,
    env: &[(String, String)],
    launch: Option<&PluginLaunch>,
) -> Result<CodexAppServer, LiveError> {
    let codex_home = env
        .iter()
        .find(|(k, _)| k == "CODEX_HOME")
        .map(|(_, v)| PathBuf::from(v))
        .ok_or_else(|| {
            LiveError::Connect(
                program.to_string(),
                "--shared-daemon needs a CODEX_HOME (none in env)".into(),
            )
        })?;
    let started = match launch {
        None => ensure_codex_daemon_in(program, &codex_home),
        Some(launch) => crate::codex::ensure_codex_daemon_launched(
            program,
            &codex_home,
            &launch.inherited_env,
            launch.machine_home.as_deref(),
        ),
    };
    started.map_err(|source| LiveError::Launch {
        program: program.to_string(),
        source,
    })?;
    let socket = codex_control_socket_path(&codex_home);
    let transport = UdsWsTransport::connect(&socket).map_err(|source| LiveError::Launch {
        program: program.to_string(),
        source,
    })?;
    CodexAppServer::connect(transport)
        .map_err(|e| LiveError::Connect(program.to_string(), e.to_string()))
}
