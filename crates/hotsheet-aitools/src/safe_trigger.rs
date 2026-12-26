//! A **reusable, safety-baked trigger**: resolve a tool, assemble the HS2-103 launch safety
//! ([`launch_safety`]) once, and drive turns against it. Shared by the CLI (`trigger`/`work`)
//! and the server's distributed driving loop (HS2-1TY7GC) so the launch machinery lives in
//! exactly one place. The per-turn output is an injected sink, so a caller renders it however
//! it likes (the CLI to stdout, the server to a quiet/log sink).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::ai_drive_plugin::{AiDriveRoute, Routed, route_plugin_trigger};
use crate::launch_safety;
use crate::registry::ConnectionRegistry;
use crate::{
    LiveError, LiveTrigger, Role, TurnControl, TurnDone, TurnEvent, drive_for, run_trigger,
    run_trigger_controlled,
};

/// A resolved tool + its HS2-103 launch isolation, reusable across turns.
pub struct SafeTrigger {
    plugin: hotsheet_plugins::Plugin,
    /// The project directory the tool runs in (readable so callers can log it).
    pub cwd: PathBuf,
    env: Vec<(String, String)>,
    journal_home: Option<PathBuf>,
    project_id: String,
    mcp_config: Option<PathBuf>,
    permission_mode: String,
    // Drive codex via its isolated-home shared daemon (reuse one instance) vs. a fresh
    // app-server process per turn (HS2-B7C66H).
    shared_daemon: bool,
    // A live permission bridge to block approvals on a human (HS2-Q1F6HV); None = decline
    // every approval, never grant one (the CLI's headless default, HS2-0G1FP6).
    permission_bridge: Option<std::sync::Arc<crate::permission::SharedPermissionBridge>>,
    // Kept alive so the shim dir survives every turn; dropped when the SafeTrigger is.
    _shim: launch_safety::ShimDir,
    // The throwaway codex CODEX_HOME (app-server tools only), kept alive for every turn.
    _codex_home: Option<launch_safety::IsolatedCodexHome>,
    // Claude's launch-scoped MCP config pins the same home as its CLI child.
    _mcp_config_file: Option<tempfile::NamedTempFile>,
    // The packaged `ai_drive` plugin a routed turn runs through (HS2-FDNC72).
    ai_drive: Option<AiDriveRoute>,
}

/// Resolve the tool, assemble the HS2-103 launch safety, and return a reusable
/// [`SafeTrigger`]. Fails (before launching anything) on the preflight gates.
pub fn prepare_trigger(
    store_path: &Path,
    tool: &str,
    project: Option<PathBuf>,
    mcp_config: Option<PathBuf>,
    permission_mode: Option<String>,
    envs: Vec<String>,
    shared_daemon: bool,
) -> Result<SafeTrigger> {
    prepare_trigger_with_home(
        store_path,
        tool,
        TriggerOptions {
            project,
            mcp_config,
            permission_mode,
            envs,
            shared_daemon,
            journal_home: Some(hotsheet_plugins::hotsheet_home()),
            persistent_codex_home: None,
            source_codex_home: None,
            plugin_dirs: None,
            // HS2-FDNC72: the package staged beside this CLI, on this command's own
            // supervisor. Without an approved package every turn stays native.
            ai_drive: AiDriveRoute::beside_executable(
                &hotsheet_plugins::hotsheet_home(),
                "hotsheet-cli",
                env!("CARGO_PKG_VERSION"),
            ),
        },
    )
}

/// Launch options for [`prepare_trigger_with_home`] (HS2-J7HJC4).
#[derive(Debug, Default)]
pub struct TriggerOptions {
    /// The checkout the tool works in; defaults to the store path.
    pub project: Option<PathBuf>,
    pub mcp_config: Option<PathBuf>,
    pub permission_mode: Option<String>,
    /// `KEY=VALUE` pairs for the launched tool.
    pub envs: Vec<String>,
    /// Drive through the shared app-server daemon (Unix control socket).
    pub shared_daemon: bool,
    /// A stable isolated `CODEX_HOME` instead of a throwaway one.
    pub persistent_codex_home: Option<PathBuf>,
    /// Explicit machine home for process provenance; tests may leave it absent.
    pub journal_home: Option<PathBuf>,
    /// Optional source for Codex auth in an isolated home; defaults to the signed-in home.
    pub source_codex_home: Option<PathBuf>,
    /// Where to find the tool's plugin; defaults to the installed plugin directories. A
    /// server passes its own (injected in tests) so it starts the plugins it discovered.
    pub plugin_dirs: Option<Vec<PathBuf>>,
    /// The packaged `ai_drive` plugin that may run this tool's turns (HS2-FDNC72). A turn
    /// uses it only when [`AiDriveRoute::admit`] allows; otherwise it drives natively.
    pub ai_drive: Option<AiDriveRoute>,
}

/// One controlled turn's inputs for [`SafeTrigger::run_turn_controlled_with_options`].
#[derive(Debug, Default)]
pub struct TurnRequest<'a> {
    pub prompt: &'a str,
    pub resume: Option<&'a str>,
    /// The resumed session's cumulative cost after its previous turn (HS2-4JPDJA).
    pub session_cost_baseline_usd: Option<f64>,
    /// Plugin-validated provider model override.
    pub model: Option<&'a str>,
    /// Plugin-validated provider effort override.
    pub effort: Option<&'a str>,
    /// Plugin-validated permission-mode override for this turn (HS2-NHRDMW); `None` keeps
    /// the mode the trigger was prepared with.
    pub permission_mode: Option<&'a str>,
    pub worker: bool,
    pub conn_id: String,
}

/// A session for [`SafeTrigger::run_turn`] to resume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResumeSession<'a> {
    /// The tool's session/thread id from an earlier [`TurnDone::session_id`].
    pub session_id: &'a str,
    /// That session's cumulative cost after its previous turn
    /// ([`TurnDone::session_cost_usd`]), so the resumed turn reports only its own cost
    /// (HS2-4JPDJA). `None` when unknown.
    pub cost_baseline_usd: Option<f64>,
}

impl<'a> ResumeSession<'a> {
    /// Resume `session_id` without a known cost baseline.
    pub fn id(session_id: &'a str) -> Self {
        Self {
            session_id,
            cost_baseline_usd: None,
        }
    }
}

pub fn prepare_trigger_with_home(
    store_path: &Path,
    tool: &str,
    options: TriggerOptions,
) -> Result<SafeTrigger> {
    let TriggerOptions {
        project,
        mcp_config,
        permission_mode,
        envs,
        shared_daemon,
        persistent_codex_home,
        journal_home,
        source_codex_home,
        plugin_dirs,
        ai_drive,
    } = options;
    let plugin = match plugin_dirs {
        Some(dirs) => hotsheet_plugins::find_in(tool, &dirs),
        None => hotsheet_plugins::find(tool),
    }
    .with_context(|| format!("unknown tool '{tool}' (no such plugin)"))?;
    let cwd = project.unwrap_or_else(|| store_path.to_path_buf());

    // `--env K=V` pairs for the launched tool (e.g. an isolated CODEX_HOME).
    let mut env: Vec<(String, String)> = envs
        .iter()
        .map(|kv| {
            kv.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .with_context(|| format!("--env expects KEY=VALUE, got '{kv}'"))
        })
        .collect::<Result<_>>()?;
    // Keep the CLI and its MCP child on one home even when a tool's app-server
    // does not forward arbitrary parent environment variables (HS2-2KNVV0).
    let hotsheet_home = env
        .iter()
        .rev()
        .find(|(key, _)| key == "HOTSHEET_HOME")
        .map(|(_, value)| PathBuf::from(value))
        .or_else(|| journal_home.clone())
        .unwrap_or_else(hotsheet_plugins::hotsheet_home);
    env.retain(|(key, _)| key != "HOTSHEET_HOME");
    env.push((
        "HOTSHEET_HOME".into(),
        hotsheet_home.to_string_lossy().into_owned(),
    ));

    // ---- HS2-103 launch safety (baked in so a bare `trigger`/`work` is safe) ----
    launch_safety::assert_trigger_project_safe(&cwd, store_path)?;

    // Codex (`app-server`) reads its MCP servers from `$CODEX_HOME`, so the `--mcp-config`
    // isolation below can't reach it. Instead, unless the caller pinned a `CODEX_HOME`, hand
    // it a throwaway MCP-free home whose only server is the Hot Sheet shim (HS2-YRDQNX) — so
    // a bare `trigger codex` can't load the user's global MCP servers (e.g. an HS1 channel).
    let transport = plugin
        .manifest
        .drive
        .as_ref()
        .map(|d| d.transport.as_str())
        .unwrap_or("");
    let is_app_server = transport == "app-server";
    let codex_home = if is_app_server && !env.iter().any(|(k, _)| k == "CODEX_HOME") {
        let store_abs = hotsheet_sync::paths::canonicalize(store_path).with_context(|| {
            format!(
                "store path does not exist: {} (run `hotsheet-cli init` first)",
                store_path.display()
            )
        })?;
        let command = launch_safety::mcp_command(&plugin.manifest.mcp.command);
        let args = plugin.mcp_args(&store_abs.to_string_lossy());
        let source = source_codex_home.unwrap_or_else(launch_safety::default_codex_home);
        let name = &plugin.manifest.mcp.server_name;
        // For the shared daemon, the home must be daemon-ready (packages symlinked, short
        // socket path); otherwise the plain isolated home is enough for a direct app-server.
        let home = if let Some(path) = persistent_codex_home {
            let program = shared_daemon
                .then(|| plugin.manifest.drive.as_ref().map(|d| d.program.as_str()))
                .flatten();
            launch_safety::IsolatedCodexHome::create_persistent_for_daemon(
                &path, &source, name, &command, &args, program,
            )?
        } else if shared_daemon {
            let program = plugin.manifest.drive.as_ref().map(|d| d.program.as_str());
            launch_safety::IsolatedCodexHome::create_for_daemon(
                &source,
                name,
                &command,
                &args,
                program.unwrap_or("codex"),
            )?
        } else {
            launch_safety::IsolatedCodexHome::create(&source, name, &command, &args)?
        };
        home.allow_linked_store_write(&store_abs)?;
        home.set_mcp_hotsheet_home(name, &hotsheet_home, tool)?;
        env.push((
            "CODEX_HOME".to_string(),
            home.path().to_string_lossy().into_owned(),
        ));
        Some(home)
    } else {
        None
    };

    // Put a `hotsheet` → `hotsheet-cli` shim (and the CLI's own dir) at the front of the
    // launched tool's PATH, so a bare `hotsheet` hits our safe CLI (not an HS1 launcher).
    let hotsheet_cli = launch_safety::hotsheet_cli()?;
    let exe_dir = hotsheet_cli
        .parent()
        .context("the hotsheet-cli executable has no parent directory")?;
    let shim = launch_safety::ShimDir::create(&hotsheet_cli)?;
    let base_path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default());
    let child_path = launch_safety::prepend_path(&[shim.path(), exe_dir], &base_path);
    launch_safety::assert_hotsheet_resolves(&child_path, shim.path())?;
    env.retain(|(k, _)| k != "PATH");
    env.push(("PATH".to_string(), child_path));
    // Commands invoked by the driven tool can attribute durable artifacts without
    // guessing from timestamps or ticket status.
    env.retain(|(key, _)| key != "HOTSHEET_ACTOR_ROLE" && key != "HOTSHEET_ACTOR_ID");
    env.push(("HOTSHEET_ACTOR_ROLE".into(), "ai".into()));
    env.push(("HOTSHEET_ACTOR_ID".into(), tool.to_owned()));

    // MCP isolation: restrict the tool to only the Hot Sheet shim by defaulting
    // `--mcp-config` to the tool's project config (Claude gets `--strict-mcp-config`).
    // This requires the tool to have been set up in the project. Codex (`app-server`)
    // isolates via its throwaway `CODEX_HOME/config.toml` above, not `--mcp-config`, so it
    // needs no project setup here.
    let mcp_config = if is_app_server {
        None
    } else {
        match mcp_config {
            Some(p) => Some(p),
            None => {
                let target = cwd.join(&plugin.manifest.mcp.target);
                if !target.exists() {
                    bail!(
                        "{tool} isn't set up for Hot Sheet in {} (no {}). Run \
                         `hotsheet-cli setup {tool}` there first — trigger needs it for HS2-103 \
                         MCP isolation.",
                        cwd.display(),
                        plugin.manifest.mcp.target
                    );
                }
                Some(target)
            }
        }
    };
    let (mcp_config, mcp_config_file) = if plugin.manifest.mcp.format == "claude-json" {
        let source = mcp_config
            .as_ref()
            .context("Claude MCP config is missing")?;
        let file = launch_safety::pin_claude_mcp_home(
            source,
            &plugin.manifest.mcp.server_name,
            &hotsheet_home,
            tool,
        )?;
        (Some(file.path().to_path_buf()), Some(file))
    } else {
        (mcp_config, None)
    };

    let permission_mode = launch_permission_mode(&plugin, permission_mode);
    Ok(SafeTrigger {
        plugin,
        cwd,
        env,
        journal_home,
        project_id: hotsheet_tls::project_id(store_path),
        mcp_config,
        // The requested mode, else the plugin's declared default (HS2-NHRDMW), else Claude's
        // historical `acceptEdits`; tool calls the mode does not pre-approve reach the
        // permission bridge (HS2-9R9YZW / HS2-Q1F6HV).
        permission_mode,
        shared_daemon,
        permission_bridge: None,
        _shim: shim,
        _codex_home: codex_home,
        _mcp_config_file: mcp_config_file,
        ai_drive,
    })
}

/// The permission mode a trigger launches with (HS2-NHRDMW): the requested mode, else the
/// plugin's declared `default_permission_mode`, else Claude's historical `acceptEdits`.
pub(crate) fn launch_permission_mode(
    plugin: &hotsheet_plugins::Plugin,
    requested: Option<String>,
) -> String {
    requested
        .or_else(|| {
            plugin
                .manifest
                .drive
                .as_ref()
                .and_then(|drive| drive.default_permission_mode.clone())
        })
        .unwrap_or_else(|| "acceptEdits".to_string())
}

impl SafeTrigger {
    /// The permission mode turns run under unless a turn overrides it (HS2-NHRDMW).
    pub fn permission_mode(&self) -> &str {
        &self.permission_mode
    }

    /// The plugin id being driven.
    pub fn tool(&self) -> &str {
        self.plugin.id()
    }

    /// Whether the resolved concrete drive exposes a working interrupt operation.
    pub fn supports_interrupt(&self) -> bool {
        drive_for(&self.plugin).is_some_and(|drive| drive.supports_interrupt())
    }

    /// Attach a live permission bridge so a driven codex's approvals **block for a human**
    /// (the server route-back) instead of declining them (HS2-Q1F6HV, HS2-0G1FP6).
    /// Builder-style.
    pub fn with_permission_bridge(
        mut self,
        bridge: std::sync::Arc<crate::permission::SharedPermissionBridge>,
    ) -> Self {
        self.permission_bridge = Some(bridge);
        self
    }

    /// Drive one turn, streaming the tool's events to `on_event` (including the terminal
    /// `Done`). Returns why it ended **and the tool's session/thread id** so a loop can pass
    /// it back as `resume` on the next turn (HS2-3C1XK3). `conn_id` labels the connection in
    /// `registry` (busy tracking) — a caller driving several tickets should pass a distinct
    /// id per ticket.
    pub fn run_turn(
        &self,
        prompt: &str,
        resume: Option<ResumeSession<'_>>,
        worker: bool,
        conn_id: String,
        registry: &mut ConnectionRegistry,
        on_event: &mut dyn FnMut(&TurnEvent),
    ) -> Result<TurnDone> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let t = LiveTrigger {
            cwd: self.cwd.clone(),
            prompt: prompt.to_string(),
            model: None,
            effort: None,
            role: if worker { Role::Worker } else { Role::Main },
            conn_id,
            resume: resume.map(|resume| resume.session_id.to_string()),
            session_cost_baseline_usd: resume.and_then(|resume| resume.cost_baseline_usd),
            mcp_config: self.mcp_config.clone(),
            permission_mode: Some(self.permission_mode.clone()),
            env: self.env.clone(),
            journal_home: self.journal_home.clone(),
            project_id: self.project_id.clone(),
            shared_daemon: self.shared_daemon,
            permission_bridge: self.permission_bridge.clone(),
            permission_timeout: None,
            plugin_launch: None,
            now_ms,
        };
        self.run_live(&t, registry, None, on_event)
            .map_err(|e| match e {
                LiveError::NotDrivable(id) => {
                    anyhow::anyhow!(
                        "'{id}' is not drivable (no [drive], or its transport isn't built yet)"
                    )
                }
                other => anyhow::Error::new(other),
            })
    }

    /// Whether this trigger's turns run through the packaged `ai_drive` plugin right now
    /// (HS2-FDNC72): a route is attached and admits this tool.
    pub fn routes_through_plugin(&self) -> bool {
        self.ai_drive
            .as_ref()
            .is_some_and(|route| route.admit(&self.plugin).is_ok())
    }

    /// Drive `t` through the admitted `ai_drive` route, else natively. A plugin that cannot
    /// take the turn before it starts leaves nothing launched, so the turn then runs
    /// natively instead of failing (HS2-FDNC72).
    fn run_live(
        &self,
        t: &LiveTrigger,
        registry: &mut ConnectionRegistry,
        control: Option<&TurnControl>,
        on_event: &mut dyn FnMut(&TurnEvent),
    ) -> std::result::Result<TurnDone, LiveError> {
        if let Some(route) = &self.ai_drive {
            match route.admit(&self.plugin) {
                Ok(()) => match route_plugin_trigger(
                    route.host(),
                    route.plugin_id(),
                    &self.plugin,
                    t,
                    registry,
                    control,
                    on_event,
                ) {
                    Routed::Ran(result) => return result,
                    Routed::Unavailable(error) => tracing::warn!(
                        tool = %self.plugin.id(),
                        %error,
                        "the packaged ai_drive plugin did not take the turn; driving natively"
                    ),
                },
                Err(why) => tracing::debug!(
                    tool = %self.plugin.id(),
                    %why,
                    "driving natively, not through the packaged ai_drive plugin"
                ),
            }
        }
        match control {
            Some(control) => {
                run_trigger_controlled(&self.plugin, t, registry, Some(control), on_event)
            }
            None => run_trigger(&self.plugin, t, registry, on_event),
        }
    }

    /// Drive one turn while accepting a thread-safe external interrupt request, with
    /// plugin-validated provider model/effort overrides.
    pub fn run_turn_controlled_with_options(
        &self,
        request: TurnRequest<'_>,
        registry: &mut ConnectionRegistry,
        control: &TurnControl,
        on_event: &mut dyn FnMut(&TurnEvent),
    ) -> Result<TurnDone> {
        let TurnRequest {
            prompt,
            resume,
            session_cost_baseline_usd,
            model,
            effort,
            permission_mode,
            worker,
            conn_id,
        } = request;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let t = LiveTrigger {
            cwd: self.cwd.clone(),
            prompt: prompt.to_string(),
            model: model.map(str::to_string),
            effort: effort.map(str::to_string),
            role: if worker { Role::Worker } else { Role::Main },
            conn_id,
            resume: resume.map(str::to_string),
            session_cost_baseline_usd,
            mcp_config: self.mcp_config.clone(),
            permission_mode: Some(
                permission_mode
                    .map(str::to_string)
                    .unwrap_or_else(|| self.permission_mode.clone()),
            ),
            env: self.env.clone(),
            journal_home: self.journal_home.clone(),
            project_id: self.project_id.clone(),
            shared_daemon: self.shared_daemon,
            permission_bridge: self.permission_bridge.clone(),
            permission_timeout: None,
            plugin_launch: None,
            now_ms,
        };
        self.run_live(&t, registry, Some(control), on_event)
            .map_err(|error| match error {
                LiveError::NotDrivable(id) => anyhow::anyhow!(
                    "'{id}' is not drivable (no [drive], or its transport isn't built yet)"
                ),
                other => anyhow::Error::new(other),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{TriggerOptions, launch_permission_mode, prepare_trigger_with_home};

    #[test]
    fn hs2_2knvv0_trigger_pins_explicit_home_in_codex_and_claude_mcp_configs() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let store = root.path().join("project.hs2");
        let codex_source = root.path().join("codex-source");
        let selected_home = root.path().join("selected-home");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(&codex_source).unwrap();
        hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("TST"))
            .unwrap();
        let git = hotsheet_ticketing::git::launch("git")
            .args(["init", "--quiet"])
            .current_dir(&store)
            .output()
            .unwrap();
        assert!(git.status.success());
        std::fs::write(
            project.join(".mcp.json"),
            r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[],"env":{}}}}"#,
        )
        .unwrap();

        for tool in ["codex", "claude"] {
            let trigger = prepare_trigger_with_home(
                &store,
                tool,
                TriggerOptions {
                    project: Some(project.clone()),
                    envs: vec![format!("HOTSHEET_HOME={}", selected_home.display())],
                    journal_home: Some(root.path().join("wrong-journal-home")),
                    source_codex_home: Some(codex_source.clone()),
                    ..TriggerOptions::default()
                },
            )
            .unwrap();
            assert!(trigger.env.iter().any(|(key, value)| {
                key == "HOTSHEET_HOME" && value == selected_home.to_str().unwrap()
            }));
            if tool == "codex" {
                let home = trigger._codex_home.as_ref().unwrap();
                let config: toml::Value = std::fs::read_to_string(home.path().join("config.toml"))
                    .unwrap()
                    .parse()
                    .unwrap();
                assert_eq!(
                    config["mcp_servers"]["hotsheet"]["env"]["HOTSHEET_HOME"].as_str(),
                    selected_home.to_str()
                );
                assert_eq!(
                    config["mcp_servers"]["hotsheet"]["env"]["HOTSHEET_ACTOR_ID"].as_str(),
                    Some("codex")
                );
            } else {
                let config: serde_json::Value = serde_json::from_slice(
                    &std::fs::read(trigger.mcp_config.as_ref().unwrap()).unwrap(),
                )
                .unwrap();
                assert_eq!(
                    config["mcpServers"]["hotsheet"]["env"]["HOTSHEET_HOME"].as_str(),
                    selected_home.to_str()
                );
                assert_eq!(
                    config["mcpServers"]["hotsheet"]["env"]["HOTSHEET_ACTOR_ID"].as_str(),
                    Some("claude")
                );
            }
        }

        let trigger = prepare_trigger_with_home(
            &store,
            "codex",
            TriggerOptions {
                project: Some(project),
                journal_home: Some(selected_home.clone()),
                source_codex_home: Some(codex_source),
                ..TriggerOptions::default()
            },
        )
        .unwrap();
        assert!(trigger.env.iter().any(|(key, value)| {
            key == "HOTSHEET_HOME" && value == selected_home.to_str().unwrap()
        }));
    }

    #[test]
    fn launch_mode_prefers_the_request_then_the_plugin_default() {
        let claude = hotsheet_plugins::find_in("claude", &[]).unwrap();
        let codex = hotsheet_plugins::find_in("codex", &[]).unwrap();
        assert_eq!(launch_permission_mode(&claude, None), "auto");
        assert_eq!(launch_permission_mode(&codex, None), "never");
        assert_eq!(
            launch_permission_mode(&claude, Some("acceptEdits".into())),
            "acceptEdits"
        );
        assert_eq!(
            launch_permission_mode(&codex, Some("on-request".into())),
            "on-request"
        );
    }
}
