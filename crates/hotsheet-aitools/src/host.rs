//! The glue that turns the declarative plugin registry + the drive interface into a
//! usable capability: build a [`Drive`] from a plugin's `[drive]` declaration, and
//! `trigger` a tool for a project — registering a [`Connection`] and running one turn.
//!
//! Tool-id-free (`docs/05` §5.1): the drive is chosen by the manifest's declared
//! transport, never by branching on which tool it is.

use hotsheet_plugins::{DriveSpec, Plugin};

use crate::acp::AcpDrive;
use crate::appserver::AppServerDrive;
use crate::claude::ClaudeChannelDrive;
use crate::drive::{Drive, DriveCtx, DriveError, Target, TurnHandle};
use crate::model_catalog::CommandModelCatalog;
use crate::registry::{Connection, ConnectionRegistry, Role};
use crate::spawn::{ContentMode, SpawnConfig, SpawnDrive};

/// Build a [`Drive`] from a plugin's `[drive]` declaration, or `None` if the plugin
/// isn't drivable (no `[drive]`) or declares a transport not built yet.
pub fn drive_for(plugin: &Plugin) -> Option<Box<dyn Drive>> {
    drive_for_spec(plugin.manifest.drive.as_ref()?)
}

/// [`drive_for`] from the `[drive]` declaration alone, which an `ai_drive` plugin receives
/// from the host instead of the whole AI-tool plugin (HS2-8Q4K4S).
pub fn drive_for_spec(spec: &DriveSpec) -> Option<Box<dyn Drive>> {
    match spec.transport.as_str() {
        // Persistent daemon — a turn on a resumed thread (Codex). The drive uses the
        // injected `AppServerClient`; `program`/`args` aren't its launch line, but `program`
        // is the daemon prestart binary exposed via `Drive::service`.
        "app-server" => Some(Box::new(AppServerDrive::with_daemon(spec.program.clone()))),
        // Persistent channel — a turn injected into a running `claude` session. Uses the
        // injected `ClaudeChannelClient`; `program`/`args` aren't its launch line.
        "claude-channel" => Some(Box::new(ClaudeChannelDrive)),
        // Spawn-per-run (agy, `codex exec` fallback): a fresh process per turn.
        "spawn" => Some(Box::new(SpawnDrive::new(SpawnConfig {
            program: spec.program.clone(),
            args: spec.args.clone(),
            content: match spec.content.as_str() {
                "stdin" => ContentMode::Stdin,
                _ => ContentMode::Arg,
            },
            interrupt: spec.interrupt,
            resume_flag: spec.resume_flag.clone(),
            model_flag: spec.model_flag.clone(),
            effort_flag: spec.effort_flag.clone(),
            model_catalog: (!spec.model_catalog_args.is_empty()).then(|| {
                CommandModelCatalog::new(
                    spec.program.clone(),
                    spec.model_catalog_args.clone(),
                    spec.runtime_effort_levels.clone(),
                    spec.runtime_default_effort.clone(),
                )
                .with_identity_policy(spec.model_catalog_identity.clone())
            }),
            error_line: spec.error_line.clone(),
        }))),
        "acp" => Some(if spec.model_catalog_args.is_empty() {
            Box::new(AcpDrive::default())
        } else {
            Box::new(AcpDrive::with_model_catalog(
                CommandModelCatalog::new(
                    spec.program.clone(),
                    spec.model_catalog_args.clone(),
                    spec.runtime_effort_levels.clone(),
                    spec.runtime_default_effort.clone(),
                )
                .with_identity_policy(spec.model_catalog_identity.clone()),
            ))
        }),
        _ => None,
    }
}

/// The result of a trigger: the registered connection's id + the running turn.
pub struct Triggered {
    pub connection_id: String,
    pub turn: Box<dyn TurnHandle>,
}

/// A failed trigger.
#[derive(Debug, thiserror::Error)]
pub enum TriggerError {
    #[error("plugin '{0}' is not drivable (no [drive], or its transport isn't built yet)")]
    NotDrivable(String),
    #[error(transparent)]
    Drive(#[from] DriveError),
}

/// What one [`trigger`] call registers and sends (HS2-J7HJC4).
#[derive(Debug)]
pub struct TriggerRequest<'a> {
    pub project: &'a str,
    pub role: Role,
    /// Caller-minted connection id (a session id).
    pub conn_id: String,
    /// The turn's prompt.
    pub content: &'a str,
    /// The tool session to resume, run as the drive's [`Target`] (HS2-C70D93): Codex
    /// resumes the thread, an ACP agent loads the session and a spawn tool gets its
    /// `resume_flag`. The Claude channel ignores it; it resumes through its spawn argument.
    pub resume: Option<&'a str>,
    /// The injected clock.
    pub now_ms: u64,
}

/// Trigger `plugin` for `project`: register a connection, run one turn with `content`,
/// and mark the connection busy. `conn_id` is caller-minted (a session id); `now_ms` is
/// the injected clock. The connection's transport is taken from the plugin's drive.
pub fn trigger(
    plugin: &Plugin,
    request: TriggerRequest<'_>,
    ctx: &DriveCtx,
    registry: &mut ConnectionRegistry,
) -> Result<Triggered, TriggerError> {
    let spec = plugin
        .manifest
        .drive
        .as_ref()
        .ok_or_else(|| TriggerError::NotDrivable(plugin.id().to_string()))?;
    trigger_declared(plugin.id(), spec, request, ctx, registry)
}

/// [`trigger`] for a tool id and its `[drive]` declaration (HS2-8Q4K4S).
pub(crate) fn trigger_declared(
    tool: &str,
    spec: &DriveSpec,
    request: TriggerRequest<'_>,
    ctx: &DriveCtx,
    registry: &mut ConnectionRegistry,
) -> Result<Triggered, TriggerError> {
    let TriggerRequest {
        project,
        role,
        conn_id,
        content,
        resume,
        now_ms,
    } = request;
    let drive = drive_for_spec(spec).ok_or_else(|| TriggerError::NotDrivable(tool.to_string()))?;
    let connection_id = registry.register(Connection {
        id: conn_id,
        project: project.to_string(),
        tool: tool.to_string(),
        role,
        transport: drive.info().transport,
        pid: None,
        started_at_ms: now_ms,
    });
    let turn = drive.run(&Target(resume.map(str::to_owned)), content, ctx)?;
    registry.note_activity(&connection_id, now_ms);
    Ok(Triggered {
        connection_id,
        turn,
    })
}
