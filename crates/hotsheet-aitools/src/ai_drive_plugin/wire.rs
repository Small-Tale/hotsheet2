//! Conversions between the host's drive types and the `ai_drive` contract (HS2-8Q4K4S).
//! Both sides use these, so an event, an outcome or a launch failure crosses the process
//! boundary unchanged.

use std::path::PathBuf;

use hotsheet_plugin_protocol::v1::{self, ai_drive_done::Reason, ai_drive_run_item::Event};
use hotsheet_plugins::DriveSpec;

use crate::drive::{
    ConversationContext, DoneReason, DriveError, PermReq, Transport, TurnEvent, Usage,
};
use crate::live::{LiveError, LiveTrigger, TurnDone};
use crate::registry::Role;

/// The `[drive]` fields a turn uses, as the host sends them.
pub(crate) fn declaration(tool: &str, spec: &DriveSpec) -> v1::AiDriveDeclaration {
    v1::AiDriveDeclaration {
        tool_id: tool.to_string(),
        transport: spec.transport.clone(),
        program: spec.program.clone(),
        args: spec.args.clone(),
        content: spec.content.clone(),
        interrupt: spec.interrupt,
        resume_flag: spec.resume_flag.clone(),
        error_line: spec.error_line.clone(),
        model_flag: spec.model_flag.clone(),
        effort_flag: spec.effort_flag.clone(),
    }
}

/// The declaration back as the loader's own `[drive]` type, with every other field at its
/// manifest default.
pub(crate) fn drive_spec(declaration: &v1::AiDriveDeclaration) -> Result<DriveSpec, String> {
    serde_json::from_value(serde_json::json!({
        "transport": declaration.transport,
        "program": declaration.program,
        "args": declaration.args,
        "content": declaration.content,
        "interrupt": declaration.interrupt,
        "resume_flag": declaration.resume_flag,
        "error_line": declaration.error_line,
        "model_flag": declaration.model_flag,
        "effort_flag": declaration.effort_flag,
    }))
    .map_err(|error| format!("invalid drive declaration: {error}"))
}

pub(crate) fn transport_name(transport: Transport) -> &'static str {
    match transport {
        Transport::ClaudeChannel => "claude_channel",
        Transport::Spawn => "spawn",
        Transport::AppServer => "app_server",
        Transport::Acp => "acp",
        Transport::Pty => "pty",
    }
}

pub(crate) fn parse_transport(name: &str) -> Option<Transport> {
    [
        Transport::ClaudeChannel,
        Transport::Spawn,
        Transport::AppServer,
        Transport::Acp,
        Transport::Pty,
    ]
    .into_iter()
    .find(|transport| transport_name(*transport) == name)
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Main => "main",
        Role::Worker => "worker",
        Role::DriveSpawned => "drive_spawned",
    }
}

fn parse_role(name: &str) -> Option<Role> {
    [Role::Main, Role::Worker, Role::DriveSpawned]
        .into_iter()
        .find(|role| role_name(*role) == name)
}

fn env_pairs(pairs: &[(String, String)]) -> Vec<v1::AiDriveEnv> {
    pairs
        .iter()
        .map(|(name, value)| v1::AiDriveEnv {
            name: name.clone(),
            value: value.clone(),
        })
        .collect()
}

/// The host's launch inputs for one turn. `inherited_env` is what a tool launched by the
/// host itself would inherit.
pub(crate) fn run_request(
    declaration: v1::AiDriveDeclaration,
    t: &LiveTrigger,
    inherited_env: &[(String, String)],
) -> v1::AiDriveRunRequest {
    v1::AiDriveRunRequest {
        drive: Some(declaration),
        cwd: t.cwd.to_string_lossy().into_owned(),
        prompt: t.prompt.clone(),
        model: t.model.clone(),
        effort: t.effort.clone(),
        role: role_name(t.role).to_string(),
        connection_id: t.conn_id.clone(),
        resume: t.resume.clone(),
        session_cost_baseline_usd: t.session_cost_baseline_usd,
        mcp_config: t
            .mcp_config
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        permission_mode: t.permission_mode.clone(),
        env: env_pairs(&t.env),
        inherited_env: env_pairs(inherited_env),
        journal_home: t
            .journal_home
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        project_id: t.project_id.clone(),
        shared_daemon: t.shared_daemon,
        now_ms: t.now_ms,
        permission_bridge: t.permission_bridge.is_some(),
        permission_timeout_ms: t
            .permission_timeout
            .map(|timeout| u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX)),
        machine_home: Some(
            hotsheet_plugins::hotsheet_home()
                .to_string_lossy()
                .into_owned(),
        ),
    }
}

/// A pending approval of the plugin's turn as a stream item (HS2-MP8ZRQ). Only what is
/// asked crosses: the host scopes it to its own project and connection.
pub(crate) fn permission_request_item(request: &crate::permission::Request) -> v1::AiDriveRunItem {
    v1::AiDriveRunItem {
        event: Some(Event::PermissionRequest(v1::AiDrivePermissionRequest {
            request_id: request.id,
            tool: request.tool.clone(),
            action: request.action.clone(),
            agent: request.agent.clone(),
        })),
    }
}

/// A withdrawn approval of the plugin's turn as a stream item (HS2-MP8ZRQ).
pub(crate) fn permission_withdrawn_item(request_id: u64) -> v1::AiDriveRunItem {
    v1::AiDriveRunItem {
        event: Some(Event::PermissionWithdrawn(v1::AiDrivePermissionWithdrawn {
            request_id,
        })),
    }
}

const ALLOW: &str = "allow";
const DENY: &str = "deny";

pub(crate) fn decision_name(decision: crate::permission::Decision) -> &'static str {
    match decision {
        crate::permission::Decision::Allow => ALLOW,
        crate::permission::Decision::Deny => DENY,
    }
}

/// A decision's wire name back. Anything but `allow` denies, so a malformed answer never
/// grants.
pub(crate) fn parse_decision(name: &str) -> crate::permission::Decision {
    if name == ALLOW {
        crate::permission::Decision::Allow
    } else {
        crate::permission::Decision::Deny
    }
}

/// The plugin's [`LiveTrigger`] for a request. The tool's environment is the inherited one
/// with each explicit pair applied after it; an inherited variable that a pair also names
/// is left out, so a lookup of the first pair by name finds the explicit value, as it does
/// in the host.
pub(crate) fn live_trigger(request: &v1::AiDriveRunRequest) -> Result<LiveTrigger, String> {
    let role =
        parse_role(&request.role).ok_or_else(|| format!("unknown role {:?}", request.role))?;
    let explicit: std::collections::HashSet<&str> =
        request.env.iter().map(|pair| pair.name.as_str()).collect();
    let env = request
        .inherited_env
        .iter()
        .filter(|pair| !explicit.contains(pair.name.as_str()))
        .chain(&request.env)
        .map(|pair| (pair.name.clone(), pair.value.clone()))
        .collect();
    Ok(LiveTrigger {
        cwd: PathBuf::from(&request.cwd),
        prompt: request.prompt.clone(),
        model: request.model.clone(),
        effort: request.effort.clone(),
        role,
        conn_id: request.connection_id.clone(),
        resume: request.resume.clone(),
        session_cost_baseline_usd: request.session_cost_baseline_usd,
        mcp_config: request.mcp_config.as_ref().map(PathBuf::from),
        permission_mode: request.permission_mode.clone(),
        env,
        journal_home: request.journal_home.as_ref().map(PathBuf::from),
        project_id: request.project_id.clone(),
        shared_daemon: request.shared_daemon,
        // The shared permission bridge stays in the host (docs/38 §38.9); the plugin's turn
        // gets a forwarding bridge of its own when the host has one (HS2-MP8ZRQ).
        permission_bridge: None,
        permission_timeout: request
            .permission_timeout_ms
            .map(std::time::Duration::from_millis),
        plugin_launch: Some(crate::live::PluginLaunch {
            inherited_env: request
                .inherited_env
                .iter()
                .map(|pair| (pair.name.clone(), pair.value.clone()))
                .collect(),
            machine_home: request.machine_home.as_ref().map(PathBuf::from),
        }),
        now_ms: request.now_ms,
    })
}

fn usage_message(usage: &Usage) -> v1::AiDriveUsage {
    v1::AiDriveUsage {
        model: usage.model.clone(),
        tokens_in: usage.tokens_in,
        tokens_out: usage.tokens_out,
        cache_read_in: usage.cache_read_in,
        cost_usd: usage.cost_usd,
        context: usage
            .context
            .as_ref()
            .map(|context| v1::AiDriveConversationContext {
                used_tokens: context.used_tokens,
                context_window_tokens: context.context_window_tokens,
                total_input_tokens: context.total_input_tokens,
                total_output_tokens: context.total_output_tokens,
            }),
    }
}

fn usage_from(usage: v1::AiDriveUsage) -> Usage {
    Usage {
        model: usage.model,
        tokens_in: usage.tokens_in,
        tokens_out: usage.tokens_out,
        cache_read_in: usage.cache_read_in,
        cost_usd: usage.cost_usd,
        context: usage.context.map(|context| ConversationContext {
            used_tokens: context.used_tokens,
            context_window_tokens: context.context_window_tokens,
            total_input_tokens: context.total_input_tokens,
            total_output_tokens: context.total_output_tokens,
        }),
    }
}

/// A streamed event, or `None` for [`TurnEvent::Done`], which travels in `finished`.
pub(crate) fn event_item(event: &TurnEvent) -> Option<v1::AiDriveRunItem> {
    let event = match event {
        TurnEvent::Output(text) => Event::Output(text.clone()),
        TurnEvent::PermissionAsked(request) => Event::PermissionAsked(v1::AiDrivePermissionAsked {
            tool: request.tool.clone(),
            summary: request.summary.clone(),
        }),
        TurnEvent::Usage(usage) => Event::Usage(usage_message(usage)),
        TurnEvent::NativeActivity { source, payload } => {
            Event::NativeActivity(v1::AiDriveNativeActivity {
                source: source.clone(),
                payload_json: payload.to_string(),
            })
        }
        TurnEvent::Done(_) => return None,
    };
    Some(v1::AiDriveRunItem { event: Some(event) })
}

/// A streamed non-terminal event back as the host's [`TurnEvent`].
pub(crate) fn turn_event(event: Event) -> Option<TurnEvent> {
    Some(match event {
        Event::Output(text) => TurnEvent::Output(text),
        Event::PermissionAsked(request) => TurnEvent::PermissionAsked(PermReq {
            tool: request.tool,
            summary: request.summary,
        }),
        Event::Usage(usage) => TurnEvent::Usage(usage_from(usage)),
        Event::NativeActivity(activity) => TurnEvent::NativeActivity {
            source: activity.source,
            // The plugin serialized a JSON value; anything else keeps its text.
            payload: serde_json::from_str(&activity.payload_json)
                .unwrap_or(serde_json::Value::String(activity.payload_json)),
        },
        Event::Finished(_)
        | Event::Failed(_)
        | Event::Started(_)
        | Event::PermissionRequest(_)
        | Event::PermissionWithdrawn(_) => return None,
    })
}

fn done_message(reason: &DoneReason) -> v1::AiDriveDone {
    let reason = match reason {
        DoneReason::Completed => Reason::Completed(v1::Empty {}),
        DoneReason::Interrupted => Reason::Interrupted(v1::Empty {}),
        DoneReason::Failed {
            exit_code,
            message,
            error_type,
            provider_limit,
        } => Reason::Failed(v1::AiDriveFailedTurn {
            exit_code: *exit_code,
            message: message.clone(),
            error_type: error_type.clone(),
            provider_limit_json: provider_limit
                .as_ref()
                .and_then(|limit| serde_json::to_string(limit).ok()),
        }),
    };
    v1::AiDriveDone {
        reason: Some(reason),
    }
}

/// The plugin's outcome. A missing reason is a protocol fault, reported as a failure.
pub(crate) fn done_reason(done: Option<v1::AiDriveDone>) -> DoneReason {
    match done.and_then(|done| done.reason) {
        Some(Reason::Completed(_)) => DoneReason::Completed,
        Some(Reason::Interrupted(_)) => DoneReason::Interrupted,
        Some(Reason::Failed(failed)) => DoneReason::Failed {
            exit_code: failed.exit_code,
            message: failed.message,
            error_type: failed.error_type,
            provider_limit: failed
                .provider_limit_json
                .and_then(|json| serde_json::from_str(&json).ok()),
        },
        None => DoneReason::failed(-1, "the ai_drive plugin reported no outcome"),
    }
}

pub(crate) fn finished_item(done: &TurnDone) -> v1::AiDriveRunItem {
    v1::AiDriveRunItem {
        event: Some(Event::Finished(v1::AiDriveTurnFinished {
            done: Some(done_message(&done.reason)),
            session_id: done.session_id.clone(),
            session_cost_usd: done.session_cost_usd,
        })),
    }
}

pub(crate) fn turn_done(finished: v1::AiDriveTurnFinished) -> TurnDone {
    TurnDone {
        reason: done_reason(finished.done),
        session_id: finished.session_id,
        session_cost_usd: finished.session_cost_usd,
    }
}

const IO_KINDS: &[std::io::ErrorKind] = &[
    std::io::ErrorKind::NotFound,
    std::io::ErrorKind::PermissionDenied,
    std::io::ErrorKind::ConnectionRefused,
    std::io::ErrorKind::ConnectionReset,
    std::io::ErrorKind::ConnectionAborted,
    std::io::ErrorKind::NotConnected,
    std::io::ErrorKind::AddrInUse,
    std::io::ErrorKind::AddrNotAvailable,
    std::io::ErrorKind::BrokenPipe,
    std::io::ErrorKind::AlreadyExists,
    std::io::ErrorKind::WouldBlock,
    std::io::ErrorKind::InvalidInput,
    std::io::ErrorKind::InvalidData,
    std::io::ErrorKind::TimedOut,
    std::io::ErrorKind::WriteZero,
    std::io::ErrorKind::Interrupted,
    std::io::ErrorKind::Unsupported,
    std::io::ErrorKind::UnexpectedEof,
    std::io::ErrorKind::OutOfMemory,
    // HS2-K6GW4E: the file errors a usage reader can meet.
    std::io::ErrorKind::IsADirectory,
    std::io::ErrorKind::NotADirectory,
    std::io::ErrorKind::StaleNetworkFileHandle,
    std::io::ErrorKind::ResourceBusy,
    std::io::ErrorKind::InvalidFilename,
];

pub(crate) fn io_kind_name(kind: std::io::ErrorKind) -> String {
    format!("{kind:?}")
}

pub(crate) fn io_error(kind: &str, message: String) -> std::io::Error {
    let kind = IO_KINDS
        .iter()
        .copied()
        .find(|known| io_kind_name(*known) == kind)
        .unwrap_or(std::io::ErrorKind::Other);
    std::io::Error::new(kind, message)
}

/// A failed launch as a stream item. `registered` says whether the turn's connection was
/// registered before it failed, as a drive refusal after registration leaves it.
pub(crate) fn failure_item(error: &LiveError, registered: bool) -> v1::AiDriveRunItem {
    let failure =
        |kind: &str, program: &str, message: String, io_kind: String| v1::AiDriveRunFailure {
            kind: kind.to_string(),
            program: program.to_string(),
            message,
            io_kind,
            registered,
        };
    let failure = match error {
        LiveError::NotDrivable(tool) => failure("not_drivable", "", tool.clone(), String::new()),
        LiveError::Launch { program, source } => failure(
            "launch",
            program,
            source.to_string(),
            io_kind_name(source.kind()),
        ),
        LiveError::Connect(program, message) => {
            failure("connect", program, message.clone(), String::new())
        }
        LiveError::Drive(DriveError::Spawn { program, source }) => failure(
            "spawn",
            program,
            source.to_string(),
            io_kind_name(source.kind()),
        ),
        LiveError::Drive(DriveError::NotConnected(message)) => {
            failure("not_connected", "", message.clone(), String::new())
        }
        LiveError::Drive(DriveError::AppServer(message)) => {
            failure("app_server", "", message.clone(), String::new())
        }
        LiveError::Drive(DriveError::Protocol(message)) => {
            failure("protocol", "", message.clone(), String::new())
        }
    };
    v1::AiDriveRunItem {
        event: Some(Event::Failed(failure)),
    }
}

/// The plugin's launch failure back as the host's [`LiveError`].
pub(crate) fn live_error(failure: v1::AiDriveRunFailure) -> LiveError {
    let v1::AiDriveRunFailure {
        kind,
        program,
        message,
        io_kind,
        ..
    } = failure;
    match kind.as_str() {
        "not_drivable" => LiveError::NotDrivable(message),
        "launch" => LiveError::Launch {
            program,
            source: io_error(&io_kind, message),
        },
        "connect" => LiveError::Connect(program, message),
        "spawn" => LiveError::Drive(DriveError::Spawn {
            program,
            source: io_error(&io_kind, message),
        }),
        "not_connected" => LiveError::Drive(DriveError::NotConnected(message)),
        "app_server" => LiveError::Drive(DriveError::AppServer(message)),
        _ => LiveError::Drive(DriveError::Protocol(message)),
    }
}

#[cfg(test)]
mod tests {
    use hotsheet_ticketing::sync_ai::{ProviderLimit, ProviderLimitKind};

    use super::*;

    fn round_trip(event: TurnEvent) -> Option<TurnEvent> {
        let item = event_item(&event)?;
        turn_event(item.event.expect("event"))
    }

    fn bare_trigger() -> LiveTrigger {
        LiveTrigger {
            cwd: PathBuf::from("/"),
            prompt: String::new(),
            model: None,
            effort: None,
            role: Role::Main,
            conn_id: "c".into(),
            resume: None,
            session_cost_baseline_usd: None,
            mcp_config: None,
            permission_mode: None,
            env: Vec::new(),
            journal_home: None,
            project_id: String::new(),
            shared_daemon: false,
            permission_bridge: None,
            permission_timeout: None,
            plugin_launch: None,
            now_ms: 0,
        }
    }

    #[test]
    fn hs2_8q4k4s_every_streamed_event_round_trips() {
        let events = [
            TurnEvent::Output("héllo".into()),
            TurnEvent::PermissionAsked(PermReq {
                tool: "Bash".into(),
                summary: "rm x".into(),
            }),
            TurnEvent::Usage(Usage {
                model: Some("model-a".into()),
                tokens_in: 10,
                tokens_out: 4,
                cache_read_in: 3,
                cost_usd: Some(0.5),
                context: Some(ConversationContext {
                    used_tokens: Some(9),
                    context_window_tokens: None,
                    total_input_tokens: Some(100),
                    total_output_tokens: Some(20),
                }),
            }),
            TurnEvent::Usage(Usage::default()),
            TurnEvent::NativeActivity {
                source: "codex-transcript".into(),
                payload: serde_json::json!({ "type": "item", "n": [1, 2] }),
            },
        ];
        for event in events {
            assert_eq!(round_trip(event.clone()), Some(event));
        }
        assert_eq!(round_trip(TurnEvent::Done(DoneReason::Completed)), None);
        // A payload that is not JSON keeps its text.
        assert_eq!(
            turn_event(Event::NativeActivity(v1::AiDriveNativeActivity {
                source: "s".into(),
                payload_json: "not json".into(),
            })),
            Some(TurnEvent::NativeActivity {
                source: "s".into(),
                payload: serde_json::Value::String("not json".into()),
            })
        );
        assert_eq!(turn_event(Event::Started(v1::Empty {})), None);
    }

    #[test]
    fn hs2_8q4k4s_every_outcome_round_trips() {
        let limit = ProviderLimit {
            kind: ProviderLimitKind::UsageLimit,
            resets_at_ms: Some(42),
            refused_before_execution: true,
        };
        let reasons = [
            DoneReason::Completed,
            DoneReason::Interrupted,
            DoneReason::failed(3, "boom"),
            DoneReason::Failed {
                exit_code: 1,
                message: None,
                error_type: Some("rate_limit".into()),
                provider_limit: Some(limit),
            },
        ];
        for reason in reasons {
            let done = TurnDone {
                reason: reason.clone(),
                session_id: Some("s1".into()),
                session_cost_usd: Some(1.25),
            };
            let Some(Event::Finished(finished)) = finished_item(&done).event else {
                panic!("finished");
            };
            let back = turn_done(finished);
            assert_eq!(back.reason, reason);
            assert_eq!(back.session_id.as_deref(), Some("s1"));
            assert_eq!(back.session_cost_usd, Some(1.25));
        }
        assert!(matches!(
            done_reason(None),
            DoneReason::Failed { exit_code: -1, .. }
        ));
    }

    #[test]
    fn hs2_8q4k4s_every_launch_failure_keeps_its_text_and_kind() {
        let io = |kind| std::io::Error::new(kind, "the reason");
        let errors = [
            LiveError::NotDrivable("tool".into()),
            LiveError::Launch {
                program: "claude".into(),
                source: io(std::io::ErrorKind::NotFound),
            },
            LiveError::Launch {
                program: "claude".into(),
                source: io(std::io::ErrorKind::Other),
            },
            LiveError::Connect("codex".into(), "refused".into()),
            LiveError::Drive(DriveError::Spawn {
                program: "agy".into(),
                source: io(std::io::ErrorKind::PermissionDenied),
            }),
            LiveError::Drive(DriveError::NotConnected("gone".into())),
            LiveError::Drive(DriveError::AppServer("bad".into())),
            LiveError::Drive(DriveError::Protocol("odd".into())),
        ];
        let kind = |error: &LiveError| match error {
            LiveError::Launch { source, .. }
            | LiveError::Drive(DriveError::Spawn { source, .. }) => Some(source.kind()),
            _ => None,
        };
        for error in errors {
            let Some(Event::Failed(failure)) = failure_item(&error, true).event else {
                panic!("failed");
            };
            assert!(failure.registered);
            let back = live_error(failure);
            assert_eq!(back.to_string(), error.to_string());
            assert_eq!(kind(&back), kind(&error));
            assert_eq!(
                std::mem::discriminant(&back),
                std::mem::discriminant(&error)
            );
        }
    }

    #[test]
    fn hs2_8q4k4s_the_launch_inputs_and_declaration_round_trip() {
        let spec: DriveSpec = toml::from_str(
            r#"
transport = "spawn"
program = "agy"
args = ["--print"]
content = "stdin"
interrupt = true
resume_flag = "--conversation"
error_line = "AGY_ERROR: "
model_flag = "--model"
effort_flag = "--effort"
"#,
        )
        .expect("spec");
        let declaration = declaration("agy", &spec);
        let back = drive_spec(&declaration).expect("spec back");
        assert_eq!(
            (
                back.transport,
                back.program,
                back.args,
                back.content,
                back.interrupt,
                back.resume_flag,
                back.error_line,
                back.model_flag,
                back.effort_flag
            ),
            (
                spec.transport,
                spec.program,
                spec.args,
                spec.content,
                spec.interrupt,
                spec.resume_flag,
                spec.error_line,
                spec.model_flag,
                spec.effort_flag
            )
        );
        for role in [Role::Main, Role::Worker, Role::DriveSpawned] {
            let t = LiveTrigger {
                cwd: PathBuf::from("/work"),
                prompt: "p".into(),
                model: Some("m".into()),
                effort: Some("high".into()),
                role,
                conn_id: "c".into(),
                resume: Some("r".into()),
                session_cost_baseline_usd: Some(0.5),
                mcp_config: Some(PathBuf::from("/mcp.json")),
                permission_mode: Some("acceptEdits".into()),
                env: vec![("A".into(), "explicit".into()), ("B".into(), "2".into())],
                journal_home: Some(PathBuf::from("/home")),
                project_id: "proj".into(),
                shared_daemon: true,
                permission_bridge: None,
                permission_timeout: None,
                plugin_launch: None,
                now_ms: 7,
            };
            let inherited = [
                ("A".to_string(), "inherited".to_string()),
                ("C".to_string(), "3".to_string()),
            ];
            let request = run_request(declaration.clone(), &t, &inherited);
            let back = live_trigger(&request).expect("trigger back");
            assert_eq!(back.role, role);
            assert_eq!(
                (
                    &back.cwd,
                    &back.prompt,
                    &back.model,
                    &back.effort,
                    &back.conn_id,
                    &back.resume,
                    back.session_cost_baseline_usd,
                    &back.mcp_config,
                    &back.permission_mode,
                ),
                (
                    &t.cwd,
                    &t.prompt,
                    &t.model,
                    &t.effort,
                    &t.conn_id,
                    &t.resume,
                    t.session_cost_baseline_usd,
                    &t.mcp_config,
                    &t.permission_mode,
                )
            );
            assert_eq!(
                (
                    &back.journal_home,
                    &back.project_id,
                    back.shared_daemon,
                    back.now_ms
                ),
                (&t.journal_home, &t.project_id, t.shared_daemon, t.now_ms)
            );
            // The inherited copy of an explicit name is dropped; explicit pairs come last.
            assert_eq!(
                back.env,
                vec![
                    ("C".to_string(), "3".to_string()),
                    ("A".to_string(), "explicit".to_string()),
                    ("B".to_string(), "2".to_string()),
                ]
            );
        }
        let mut bad = run_request(declaration, &bare_trigger(), &[]);
        bad.role = "boss".into();
        assert!(live_trigger(&bad).is_err());
        for transport in [
            Transport::ClaudeChannel,
            Transport::Spawn,
            Transport::AppServer,
            Transport::Acp,
            Transport::Pty,
        ] {
            assert_eq!(parse_transport(transport_name(transport)), Some(transport));
        }
        assert_eq!(parse_transport("carrier-pigeon"), None);
    }

    #[test]
    fn hs2_8q4k4s_request_debug_output_names_no_environment_value() {
        let request = run_request(
            v1::AiDriveDeclaration::default(),
            &bare_trigger(),
            &[("TOKEN".to_string(), "secret-value".to_string())],
        );
        let shown = format!("{request:?}");
        assert!(!shown.contains("secret-value"), "{shown}");
        let pair = format!("{:?}", request.inherited_env[0]);
        assert!(
            pair.contains("TOKEN") && !pair.contains("secret-value"),
            "{pair}"
        );
    }
}
