//! Terminal launch, shell history, session registration, and session cleanup.

use super::native_profile_launch::{native_profile_env, revalidate_native_profile};
use crate::api_error::ApiError;
use crate::routes::launch_provider_order::{self, DEFAULT_LAUNCH_TOOL};
use crate::routes::permissions::{discovered_ai_tools, now_ms};
use crate::routes::session_messages;
use crate::routes::terminals::{
    OpenTerminalReq, TerminalInfo, broker_err, broker_info, read_terminal_settings_for, term_info,
    term_key, terminal_replay_bytes,
};
use crate::{AppState, multistore, now, terminal_broker, terminal_names};
use axum::extract::State;
use axum::http::StatusCode;
use axum::{Extension, Json};
use hotsheet_model::Ulid;
use hotsheet_sync::LockExt;
use hotsheet_terminals::native_profile::PROFILE_DIRECTORY_ENV;
use hotsheet_ticketing::{FsStore, Settings, ops};
use std::path::Path as FsPath;

/// Named native credential contexts require the same host trust as other machine-local
/// paths. The normal terminal launch remains available under its existing access rules.
pub(crate) async fn open_terminal(
    State(state): State<AppState>,
    Extension(caller): Extension<crate::routes::auth::Caller>,
    Json(req): Json<OpenTerminalReq>,
) -> Result<Json<TerminalInfo>, ApiError> {
    if req.native_auth_profile.is_some()
        && !crate::routes::auth::Caller::host_trusted(Some(&caller))
    {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "native authentication profiles require host access",
        ));
    }
    open_terminal_impl(State(state), Json(req)).await
}

/// `POST /terminals` `{command?, shell_command?, args?, cwd?, id?, connect?}` — open (or
/// reattach to) a PTY. `shell_command` runs text through the user's default shell and then keeps the
/// terminal open interactively so its output stays visible (HS2-2BKPGK); with no launch field, that
/// shell is opened interactively.
pub(crate) async fn open_terminal_impl(
    State(state): State<AppState>,
    Json(mut req): Json<OpenTerminalReq>,
) -> Result<Json<TerminalInfo>, ApiError> {
    match req.continue_from.take() {
        Some(source) => open_continued_terminal(state, req, source).await,
        None => open_terminal_checked(state, req).await,
    }
}

/// HS2-7NSYRN: "Continue with <next>" on terminal `source`'s limit halt. The new terminal
/// opens as any other; its tool's first pushed message is the halted session's transcript,
/// framed as context only, when that session's record can be read and the new tool takes
/// messages. The reply's `seed` says which.
async fn open_continued_terminal(
    state: AppState,
    mut req: OpenTerminalReq,
    source: String,
) -> Result<Json<TerminalInfo>, ApiError> {
    // The seed is held under the new terminal's id before it opens, so a readiness event
    // that lands during the launch delivers it.
    let id = req
        .id
        .get_or_insert_with(|| Ulid::new().to_string())
        .clone();
    let target = req.connect.clone();
    let read_state = state.clone();
    let (text, seed) =
        tokio::task::spawn_blocking(move || super::continue_seed::prepare(&read_state, &source))
            .await
            .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    if let Some(text) = &text {
        crate::routes::ticket_terminals::hold(&state, &id, text);
    }
    let Json(mut info) = match open_terminal_checked(state.clone(), req).await {
        Ok(info) => info,
        Err(error) => {
            crate::routes::ticket_terminals::forget(&state, &id);
            return Err(error);
        }
    };
    let receives = info
        .tool
        .as_deref()
        .or(target.as_deref())
        .is_some_and(|tool| super::continue_seed::can_receive(&state, tool));
    info.seed = Some(match text {
        Some(_) if receives => {
            crate::routes::ticket_terminals::retry(&state, &info.id);
            seed
        }
        Some(_) => {
            crate::routes::ticket_terminals::forget(&state, &id);
            seed.undeliverable()
        }
        None => seed,
    });
    Ok(Json(info))
}

/// [`open_terminal_impl`] once any continuation is resolved.
async fn open_terminal_checked(
    state: AppState,
    req: OpenTerminalReq,
) -> Result<Json<TerminalInfo>, ApiError> {
    if req.native_auth_profile.is_some()
        && (req
            .connect
            .as_deref()
            .is_none_or(|tool| tool == DEFAULT_LAUNCH_TOOL)
            || req.command.is_some()
            || req.shell_command.is_some())
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "a native authentication profile requires an explicit AI tool",
        ));
    }
    if req.connect.as_deref() == Some(DEFAULT_LAUNCH_TOOL) {
        return open_default_terminal(state, req).await.map(Json);
    }
    open_terminal_with(state, req).await
}

/// HS2-3NE8RA: `connect: "default"` opens an AI shell on the first available provider of the
/// project's saved order, each with its own saved model and effort, as a default AI chat does
/// (HS2-1D2JED). The reply carries the started `tool` and the `launch` outcome.
async fn open_default_terminal(
    state: AppState,
    req: OpenTerminalReq,
) -> Result<TerminalInfo, ApiError> {
    if req.command.is_some() || req.shell_command.is_some() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "a default AI shell cannot also run a command",
        ));
    }
    let settings = req
        .cwd
        .as_deref()
        .and_then(|cwd| super::usage_store::checkout_containing(&state, FsPath::new(cwd)))
        .map_or_else(
            || Settings::with_global_home(state.store.root(), state.machine_home()),
            |checkout| checkout.settings(),
        );
    let order = launch_provider_order::launch_plan(&state, &settings)
        .await?
        .ok_or_else(|| {
            ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "no AI tool is installed")
        })?;
    let (mut info, outcome) = launch_provider_order::launch_first(order, |candidate| {
        let attempt = OpenTerminalReq {
            connect: Some(candidate.tool),
            model: candidate.model,
            effort: candidate.effort,
            ..req.clone()
        };
        let state = state.clone();
        async move {
            open_terminal_with(state, attempt)
                .await
                .map(|Json(info)| info)
        }
    })
    .await?;
    info.launch = Some(outcome);
    Ok(info)
}

async fn open_terminal_with(
    state: AppState,
    req: OpenTerminalReq,
) -> Result<Json<TerminalInfo>, ApiError> {
    let id = req.id.clone().unwrap_or_else(|| Ulid::new().to_string());
    let fence = LaunchFence::new(req.launch_within_ms);
    let launch_state = state.clone();
    let launch_id = id.clone();
    // Setup and model discovery may launch subprocesses or wait for a shared catalog
    // lock. Keep the entire synchronous preparation off Tokio workers (HS2-Y7W3Z4).
    let (launch, req, replay_bytes) = tokio::task::spawn_blocking(move || {
        let launch = terminal_launch(&launch_state, &req, &launch_id)?;
        revalidate_native_profile(&launch_state, &req, &launch.env)?;
        // New terminals retain the configured replay so a reconnect restores about what the
        // client keeps (HS2-Y5DYC0); a reattach keeps the size it was spawned with.
        let replay_bytes = terminal_replay_bytes(&launch_state);
        Ok::<_, ApiError>((launch, req, replay_bytes))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    // Only a freshly spawned AI terminal registers its session-push adapter (HS2-PEJ962); a
    // reattach keeps the adapter (and port) its original launch registered.
    let push = launch.push;
    let broker_push = launch.broker_push;
    let startup_push = launch.startup_push;
    let kind = if req.connect.is_some() {
        hotsheet_terminals::TerminalKind::Ai
    } else {
        hotsheet_terminals::TerminalKind::Shell
    };
    // Record a launch directory for every terminal, even one whose shell never reports OSC 7:
    // it is what keeps a checkout's stores hosted while the terminal lives (HS2-R5KV1Q).
    let cwd = req
        .cwd
        .clone()
        .unwrap_or_else(|| state.store.root().to_string_lossy().into_owned());
    let connection_project = terminal_permission_project(&state, &req);
    // HS2-62099G: the last point before anything runs. A caller that already gave up
    // would never record this terminal, so a late launch spawns nothing. A caller
    // that disconnects drops this handler before it gets here.
    fence.check()?;

    // Broker mode: the PTY lives in the detached broker (survives a server restart).
    if let Some(tb) = &state.terminal_broker {
        // Newly-spawned vs reattach: a pre-check keeps the `connect` busy feed one-per-terminal
        // (no duplicate poll task on a reattach), mirroring the in-process path.
        let previously_alive = matches!(tb.info(&id).await, Ok(Some(info)) if info.alive);
        let resp = tb
            .call(hotsheet_terminals::BrokerRequest::Open {
                id: id.clone(),
                kind,
                command: launch.command,
                args: launch.args,
                cwd: Some(cwd),
                env: launch.env,
                replay_bytes: Some(replay_bytes),
                push: broker_push.map(Box::new),
            })
            .await
            .map_err(|e| ApiError::terminal_broker(&e))?;
        let info = match resp {
            hotsheet_terminals::BrokerResponse::Terminal { info } => info,
            other => return Err(broker_err(other)),
        };
        // A current broker reports the atomic Open decision. Older brokers do not, so
        // fall back to the pre-Open liveness check for compatibility.
        let newly_spawned = info.spawned.unwrap_or(!previously_alive);
        // Tool-in-terminal (HS2-4M67VN): register a live connection + feed its busy from the
        // broker-hosted terminal's inference (polled over the socket), once per fresh terminal.
        if newly_spawned {
            match &req.connect {
                Some(tool) => {
                    register_broker_terminal_connection(
                        &state,
                        &id,
                        tool,
                        &connection_project,
                        tb.clone(),
                        info.native_profile.clone(),
                    );
                    if let Some(push) = push {
                        session_messages::register(&state, &id, push);
                    } else if let Some(spec) = &startup_push {
                        session_messages::register_startup_push(&state, &id, spec);
                    }
                }
                None => watch_broker_terminal_session_exit(
                    &state,
                    &id,
                    terminal_session_worker_id(&id),
                    tb.clone(),
                ),
            }
        } else if info.kind == hotsheet_terminals::TerminalKind::Ai {
            // A fresh server may open the existing PTY before its startup resumption ran.
            // Register the connection as well as its push adapter in that case.
            let original_tool = info
                .worker
                .as_deref()
                .and_then(|worker| worker.strip_suffix(&format!("-{id}")))
                .filter(|tool| !tool.is_empty())
                .or(req.connect.as_deref());
            if let Some(tool) = original_tool {
                if state.drive_registry.lock_or_recover().get(&id).is_none() {
                    let project = terminal_project_for_cwd(&state, info.cwd.as_deref());
                    register_broker_terminal_connection(
                        &state,
                        &id,
                        tool,
                        &project,
                        tb.clone(),
                        info.native_profile.clone(),
                    );
                }
                if session_messages::adapter(&state, &id).is_none() {
                    restore_broker_push(&state, &id, tb, BROKER_RESUME_CALL_LIMIT).await;
                }
            }
        }
        return Ok(Json(broker_info(info)));
    }

    let spec = hotsheet_terminals::TermSpec {
        kind,
        command: launch.command,
        args: launch.args,
        cwd: Some(std::path::PathBuf::from(cwd)),
        env: launch.env,
        rows: 24,
        cols: 80,
        replay_bytes: usize::try_from(replay_bytes).unwrap_or(usize::MAX),
        provenance: Some(hotsheet_terminals::ProcessProvenance {
            machine_home: state.machine_home().to_path_buf(),
            supervisor: "machine-server".into(),
            // The store's bounded project id, as the detached broker records it. The term
            // key's store path is a machine-local path the journal rejects (HS2-F0S155).
            project_id: hotsheet_tls::project_id(state.store.root()),
            session_id: id.clone(),
            binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
        }),
    };
    let (term, newly_spawned) = state
        .terminals
        .get_or_spawn_with_status(term_key(&state, &id), spec)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?;

    // Tool-in-terminal (HS2-4M67VN): register a live connection + feed its busy from the
    // terminal's inference, once per fresh terminal (not on a reattach).
    if newly_spawned {
        match &req.connect {
            Some(tool) => {
                register_terminal_connection(&state, &id, tool, &connection_project, term.clone());
                if let Some(push) = push {
                    session_messages::register(&state, &id, push);
                } else if let Some(spec) = &startup_push {
                    session_messages::register_startup_push(&state, &id, spec);
                }
            }
            None => {
                watch_terminal_session_exit(&state, term.clone(), terminal_session_worker_id(&id))
            }
        }
    }
    Ok(Json(term_info(&term, &id)))
}

/// HS2-62099G: the window a caller waits for a launch's answer, measured from the
/// request's arrival. A launch whose window has passed before its terminal spawns is
/// refused, so a caller that timed out never leaves a terminal running untracked.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LaunchFence(Option<std::time::Instant>);

impl LaunchFence {
    pub(crate) fn new(within_ms: Option<u64>) -> Self {
        Self(within_ms.and_then(|ms| {
            std::time::Instant::now().checked_add(std::time::Duration::from_millis(ms))
        }))
    }

    pub(crate) fn check(self) -> Result<(), ApiError> {
        match self.0 {
            Some(deadline) if std::time::Instant::now() >= deadline => Err(ApiError::new(
                StatusCode::CONFLICT,
                "the launch window passed before the terminal started; nothing was started",
            )),
            _ => Ok(()),
        }
    }
}

/// Compose the caller's explicit command, a plugin-declared interactive launch, or the user's
/// default shell. Connect-only launch performs setup first so MCP/instructions/hooks exist before
/// the tool starts, resolves the program without a shell, and injects this server's permission
/// route.
struct PreparedTerminalLaunch {
    command: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    /// The session-push adapter for a push-capable AI launch (HS2-PEJ962).
    push: Option<std::sync::Arc<dyn hotsheet_aitools::session_push::SessionPush>>,
    broker_push: Option<hotsheet_terminals::BrokerPushState>,
    /// HS2-THVXSE (HS2-4R5MNJ): the manifest mechanism whose startup adapter a fresh session
    /// gets until its hook reports.
    startup_push: Option<hotsheet_plugins::SessionPushSpec>,
}

fn terminal_launch(
    state: &AppState,
    req: &OpenTerminalReq,
    terminal_id: &str,
) -> Result<PreparedTerminalLaunch, ApiError> {
    if let Some(shell_command) = &req.shell_command {
        if req.command.is_some() || req.connect.is_some() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "shell_command cannot be combined with command or connect",
            ));
        }
        let command = user_default_shell();
        return Ok(PreparedTerminalLaunch {
            args: shell_command_args(shell_command, &command),
            env: terminal_session_env(state, req, terminal_id, &command)?,
            command,
            push: None,
            broker_push: None,
            startup_push: None,
        });
    }
    if let Some(command) = &req.command {
        return Ok(PreparedTerminalLaunch {
            command: command.clone(),
            args: req.args.clone(),
            env: terminal_session_env(state, req, terminal_id, command)?,
            push: None,
            broker_push: None,
            startup_push: None,
        });
    }
    let Some(tool) = req.connect.as_deref() else {
        let command = user_default_shell();
        return Ok(PreparedTerminalLaunch {
            env: terminal_session_env(state, req, terminal_id, &command)?,
            command,
            args: req.args.clone(),
            push: None,
            broker_push: None,
            startup_push: None,
        });
    };
    let plugin = hotsheet_plugins::find_in(tool, &state.plugin_dirs)
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, format!("unknown tool '{tool}'")))?;
    let launch = plugin.manifest.launch.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("plugin '{tool}' does not declare an interactive launch"),
        )
    })?;
    let resolve_program = || {
        hotsheet_aitools::launch_safety::resolve_program(&launch.program)
            .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))
    };
    // HS2-H5VMV9: only a named profile needs the verified executable before setup.
    // Ordinary launches validate the requested model/effort before resolving the program.
    let (native_program, native_env) = match &req.native_auth_profile {
        Some(alias) => {
            let program = resolve_program()?;
            let env = native_profile_env(
                state,
                &plugin,
                alias,
                &program,
                // HS2-RR7J5R: the tool's registered status-line reader proves the profile.
                |program, expected| {
                    hotsheet_aitools::status_line::verify_native_profile(
                        "claude", program, expected,
                    )
                },
            )?;
            (Some(program), env)
        }
        None => (None, Vec::new()),
    };
    let native_dir = native_env
        .iter()
        .find(|(key, _)| key == PROFILE_DIRECTORY_ENV)
        .map(|(_, directory)| FsPath::new(directory));
    let root = state.store.root();
    // HS2-MBDKWQ: an AI terminal opened in a registered checkout (from the drawer, or by an
    // orchestrator) starts with that checkout's own MCP, instruction and hook
    // configuration, set up against the checkout's linked store, and the HS1 launch-safety
    // check looks at that checkout. Without a cwd in a registered checkout the serving
    // store is set up, as before.
    let checkout = req
        .cwd
        .as_deref()
        .and_then(|cwd| super::usage_store::checkout_containing(state, FsPath::new(cwd)));
    match checkout {
        Some(checkout) => {
            let project = FsPath::new(&checkout.root);
            hotsheet_aitools::launch_safety::assert_no_hs1(project)
                .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?;
            let store =
                hotsheet_orchestration::setup_store(&checkout, Some(root)).ok_or_else(|| {
                    ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "the checkout has no Git ticket store to set the tool up against",
                    )
                })?;
            if let Some(directory) = native_dir {
                hotsheet_launch::setup::run_setup_for_native_profile(
                    &store,
                    project,
                    plugin.clone(),
                    directory,
                )
            } else {
                hotsheet_launch::setup::run_setup_in(
                    &store,
                    project,
                    Some(tool),
                    false,
                    &state.plugin_dirs,
                )
            }
            .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?;
        }
        None => {
            hotsheet_aitools::launch_safety::assert_no_hs1(root)
                .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?;
            if let Some(directory) = native_dir {
                hotsheet_plugins::setup::run_setup_for_native_profile(
                    root,
                    root,
                    plugin.clone(),
                    directory,
                )
            } else {
                hotsheet_plugins::run_setup_in(
                    root,
                    root,
                    Some(tool),
                    false,
                    None,
                    &state.plugin_dirs,
                )
            }
            .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?;
        }
    }
    if req.model.is_some() || req.effort.is_some() {
        hotsheet_plugins::validate_ai_defaults(
            &discovered_ai_tools(state, false),
            &hotsheet_plugins::AiToolDefaults {
                tool: tool.to_string(),
                model: req.model.clone(),
                effort: req.effort.clone(),
                ..Default::default()
            },
        )
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?;
    }
    let program = match native_program {
        Some(program) => program,
        None => resolve_program()?,
    };
    // HS2-THVXSE: a mechanism may run this program through a supervisor in this executable
    // (OpenCode v2's private server beside its TUI, HS2-W42KWS), probing the program to decide.
    let supervised = match plugin.manifest.session_push.as_ref() {
        Some(spec) => hotsheet_aitools::session_push::supervised_launch(spec, &program)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?,
        None => None,
    };
    let mut env = terminal_permission_route_env(state, req, terminal_id);
    env.push(("HOTSHEET_AGENT".to_string(), tool.to_string()));
    // The session's worker id: its claims are released when the terminal exits (HS2-1VAW1C).
    let worker_id = hotsheet_aitools::session_worker_id(tool, terminal_id);
    // An AI terminal session's CLI/MCP mutations act as `ai` (HS2-RD4M29).
    env.extend(
        hotsheet_aitools::ai_session_actor_env(&worker_id)
            .map(|(key, value)| (key.to_string(), value)),
    );
    env.push((hotsheet_aitools::WORKER_ID_ENV.to_string(), worker_id));
    // HS2-2DPGDY: an orchestrator-started session's role is in its environment for
    // any tool, whether or not it can take a message from its host.
    if let Some(role) = req.session_role.as_deref() {
        // HS2-HCW7MD: the planner of an orchestration project is a role too.
        let Some(role) = hotsheet_ticketing::orchestration::SessionRole::from_code(role) else {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "session_role must be worker, dispatcher, integrator or planner",
            ));
        };
        env.push(("HOTSHEET_SESSION_ROLE".to_string(), role.code().to_string()));
        env.push(("HOTSHEET_ROLE_SKILL".to_string(), role.skill().to_string()));
    }
    let mut args = if supervised.is_some() {
        Vec::new()
    } else {
        plugin
            .launch_args(req.model.as_deref(), req.effort.as_deref())
            .unwrap_or_default()
    };
    // HS2-2DPGDY: a first prompt goes on the command line only for a plugin that
    // declares how its launch takes one.
    if let Some(prompt) = req
        .initial_prompt
        .as_deref()
        .filter(|prompt| !prompt.trim().is_empty())
        && let Some(prompt_args) = plugin.prompt_args(prompt)
    {
        args.extend(prompt_args);
    }
    // A push-capable tool is launched reachable: its declared port/password wiring is
    // appended so `POST /connections/{id}/message` can deliver into it (HS2-PEJ962).
    let directory = req
        .cwd
        .clone()
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    let mut push =
        session_messages::prepare_session_push(&plugin, &directory, req.model.as_deref())?;
    let startup_push = plugin
        .manifest
        .session_push
        .as_ref()
        .filter(|spec| hotsheet_aitools::session_push::has_startup_adapter(spec))
        .cloned();
    if let Some(prepared) = &push {
        args.extend(prepared.args.iter().cloned());
        env.extend(prepared.env.iter().cloned());
    }
    let command = if let Some(supervised) = &supervised {
        let prepared = push.as_mut().ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "{} requires session push wiring",
                    plugin.manifest.display_name
                ),
            )
        })?;
        session_messages::prepare_supervised(prepared, supervised);
        args = hotsheet_aitools::session_push::supervised_args(
            supervised,
            &program,
            prepared.broker_state.port,
            req.model.as_deref(),
            req.initial_prompt
                .as_deref()
                .filter(|prompt| !prompt.trim().is_empty()),
        );
        std::env::current_exe()
            .map_err(|error| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!(
                        "finding the {} supervisor: {error}",
                        plugin.manifest.display_name
                    ),
                )
            })?
            .to_string_lossy()
            .into_owned()
    } else {
        program.to_string_lossy().into_owned()
    };
    env.extend(native_env);
    Ok(PreparedTerminalLaunch {
        command,
        args,
        env,
        broker_push: push.as_ref().map(|prepared| prepared.broker_state.clone()),
        push: push.map(|prepared| prepared.adapter),
        startup_push,
    })
}

fn user_default_shell() -> String {
    #[cfg(windows)]
    let (variable, fallback) = ("COMSPEC", "cmd.exe");
    #[cfg(not(windows))]
    let (variable, fallback) = ("SHELL", "/bin/sh");

    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| fallback.to_string())
}

/// Build the shell args that run a custom command button. The terminal must stay open with the
/// output visible instead of exiting the moment the command finishes (HS2-2BKPGK): on Windows `/K`
/// runs the command and keeps the prompt (vs `/C`, which exits); on POSIX the command runs and then
/// execs an interactive login shell.
fn shell_command_args(command: &str, shell: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        let _ = shell;
        vec![
            "/D".to_string(),
            "/S".to_string(),
            "/K".to_string(),
            command.to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![
            "-lc".to_string(),
            format!("{command}\nexec {} -il", shell_single_quote(shell)),
        ]
    }
}

/// Single-quote a shell word so a shell path with spaces or quotes stays one argument.
#[cfg(not(windows))]
fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub(crate) use hotsheet_ticketing::INHERIT_GLOBAL_SHELL_HISTORY_SETTING;

/// Per-terminal shell history lives under the state's injected machine home, never a
/// direct `HOTSHEET_HOME` read (HS2-FQEESP).
fn terminal_history_home(state: &AppState) -> std::path::PathBuf {
    state.machine_home().join("terminal-history")
}

fn history_key(value: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(value.as_bytes()))[..16].to_string()
}

fn shell_history_environment(
    history_home: &FsPath,
    project: &FsPath,
    terminal_id: &str,
    command: &str,
    inherit: bool,
) -> std::io::Result<Vec<(String, String)>> {
    let original = std::env::var_os("ZDOTDIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from));
    shell_history_environment_with_startup_dir(
        history_home,
        project,
        terminal_id,
        command,
        inherit,
        original.as_deref(),
    )
}

// Keep the real shell startup source injectable so tests never run a developer's dotfiles.
fn shell_history_environment_with_startup_dir(
    history_home: &FsPath,
    project: &FsPath,
    terminal_id: &str,
    command: &str,
    inherit: bool,
    original: Option<&FsPath>,
) -> std::io::Result<Vec<(String, String)>> {
    if inherit {
        return Ok(Vec::new());
    }
    let shell = FsPath::new(command)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(command)
        .trim_start_matches('-');
    let project_key = history_key(&project.to_string_lossy());
    let terminal_key = history_key(terminal_id);
    match shell {
        "bash" => {
            let directory = history_home.join(&project_key).join(&terminal_key);
            std::fs::create_dir_all(&directory)?;
            Ok(vec![(
                "HISTFILE".into(),
                directory
                    .join(format!("{shell}_history"))
                    .to_string_lossy()
                    .into_owned(),
            )])
        }
        "zsh" => {
            let directory = history_home.join(&project_key).join(&terminal_key);
            let zdotdir = directory.join("zdotdir");
            let history = directory.join("zsh_history");
            std::fs::create_dir_all(&zdotdir)?;
            let quoted = |path: &FsPath| path.to_string_lossy().replace('\'', "'\\''");
            for name in [".zshenv", ".zprofile", ".zshrc", ".zlogin", ".zlogout"] {
                let source = original
                    .map(|root| root.join(name))
                    .filter(|path| path != &zdotdir.join(name));
                let source_line = source.map_or_else(String::new, |path| {
                    format!(
                        "[[ -r '{}' ]] && source '{}'\n",
                        quoted(&path),
                        quoted(&path)
                    )
                });
                std::fs::write(
                    zdotdir.join(name),
                    format!(
                        "{source_line}export ZDOTDIR='{}'\nexport HISTFILE='{}'\nexport SHELL_SESSIONS_DISABLE=1\n",
                        quoted(&zdotdir),
                        quoted(&history)
                    ),
                )?;
            }
            Ok(vec![
                ("HISTFILE".into(), history.to_string_lossy().into_owned()),
                ("ZDOTDIR".into(), zdotdir.to_string_lossy().into_owned()),
                ("SHELL_SESSIONS_DISABLE".into(), "1".into()),
            ])
        }
        // Fish selects a durable history file by session name. Keeping XDG_DATA_HOME intact
        // preserves the user's functions and universal variables while isolating recall.
        "fish" => Ok(vec![(
            "fish_history".into(),
            format!("hotsheet_{project_key}_{terminal_key}"),
        )]),
        _ => Ok(Vec::new()),
    }
}

/// The permission route-back every Hot Sheet terminal carries, so a hook-capable tool
/// (Claude, Codex) started by hand in a shell raises its permission prompts in the app just
/// like a Connect-launched one (HS2-HE4AVD). Without a known server URL, only the project is
/// set and the tool's native prompt stays in charge.
pub(crate) fn terminal_permission_route_env(
    state: &AppState,
    req: &OpenTerminalReq,
    terminal_id: &str,
) -> Vec<(String, String)> {
    let project = terminal_permission_project(state, req);
    let permission_identity = terminal_permission_identity(state, req.cwd.as_deref());
    let mut env = vec![
        (
            "HOTSHEET_SECRET".to_string(),
            state.secret.expose().to_owned(),
        ),
        ("HOTSHEET_PROJECT".to_string(), project),
        (
            "HOTSHEET_PERMISSION_PROJECT".to_string(),
            permission_identity,
        ),
        (
            "HOTSHEET_HOME".to_string(),
            state.machine_home().display().to_string(),
        ),
        // Lets a tool's hook adapter report a halted session against this tab (HS2-HJ4D1H).
        ("HOTSHEET_TERMINAL_ID".to_string(), terminal_id.to_string()),
    ];
    if let Some(url) = state.terminal_server_url.lock_or_recover().as_ref() {
        env.push(("HOTSHEET_SERVER".to_string(), url.clone()));
    }
    env
}

pub(crate) fn terminal_permission_project(state: &AppState, req: &OpenTerminalReq) -> String {
    terminal_project_for_cwd(state, req.cwd.as_deref())
}

fn terminal_permission_identity(state: &AppState, cwd: Option<&str>) -> String {
    let cwd = cwd.unwrap_or_else(|| state.store.root().to_str().unwrap_or_default());
    let cwd = hotsheet_sync::paths::canonicalize(FsPath::new(cwd)).unwrap_or_else(|_| cwd.into());
    let checkout = super::usage_store::checkout_containing(state, &cwd);
    checkout.map_or_else(
        || format!("unregistered:{}", cwd.display()),
        |checkout| {
            let identity = checkout.permission_identity();
            // HS2-55P61R: loading the checkout vault may wait on an OS keychain access
            // prompt. The launch needs only the identity; a permission request for this
            // checkout registers the vault itself before it can auto-answer, so a
            // background load never weakens a decision.
            let background = state.clone();
            let register = identity.clone();
            let spawned = std::thread::Builder::new()
                .name("checkout-permission-rules".into())
                .spawn(move || {
                    background.register_checkout_permission_rules(&register);
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "checkout permission vault load not started");
            }
            identity
        },
    )
}

fn terminal_project_for_cwd(state: &AppState, cwd: Option<&str>) -> String {
    let Some(cwd) = cwd else {
        return state.store.root().display().to_string();
    };
    let cwd = hotsheet_sync::paths::canonicalize(FsPath::new(cwd)).unwrap_or_else(|_| cwd.into());
    if let Some(checkout) = super::usage_store::checkout_containing(state, &cwd) {
        return checkout.root;
    }
    cwd.display().to_string()
}

/// Shell and command terminals: [`terminal_shell_history_env`] plus the session worker id.
fn terminal_session_env(
    state: &AppState,
    req: &OpenTerminalReq,
    terminal_id: &str,
    command: &str,
) -> Result<Vec<(String, String)>, ApiError> {
    let mut env = terminal_shell_history_env(state, req, terminal_id, command)?;
    env.push((
        hotsheet_aitools::WORKER_ID_ENV.to_string(),
        terminal_session_worker_id(terminal_id),
    ));
    Ok(env)
}

/// Shell and command terminals: per-terminal shell history plus the permission route-back.
fn terminal_shell_history_env(
    state: &AppState,
    req: &OpenTerminalReq,
    terminal_id: &str,
    command: &str,
) -> Result<Vec<(String, String)>, ApiError> {
    let mut env = terminal_permission_route_env(state, req, terminal_id);
    env.extend(terminal_shell_history_only_env(
        state,
        req,
        terminal_id,
        command,
    )?);
    Ok(env)
}

fn terminal_shell_history_only_env(
    state: &AppState,
    req: &OpenTerminalReq,
    terminal_id: &str,
    command: &str,
) -> Result<Vec<(String, String)>, ApiError> {
    let inherit =
        read_terminal_settings_for(state, req.cwd.as_deref())?.inherit_global_shell_history;
    let project = req
        .cwd
        .as_deref()
        .map(FsPath::new)
        .unwrap_or_else(|| state.store.root());
    shell_history_environment(
        &terminal_history_home(state),
        project,
        terminal_id,
        command,
        inherit,
    )
    .map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("preparing terminal history: {error}"),
        )
    })
}

/// Register a launched-in-terminal tool as a `Pty` connection on the shared registry and
/// spawn a background task that feeds the terminal's busy/idle into it until the child exits
/// (HS2-4M67VN). The connection id is the terminal id, so `GET /connections` and the terminal
/// surfaces line up.
fn register_terminal_connection(
    state: &AppState,
    id: &str,
    tool: &str,
    project: &str,
    term: std::sync::Arc<hotsheet_terminals::Terminal>,
) {
    let registry = state.drive_registry();
    let generation = {
        let mut r = registry.lock_or_recover();
        r.register_tracked(hotsheet_aitools::Connection {
            id: id.to_string(),
            project: project.to_string(),
            tool: tool.to_string(),
            role: hotsheet_aitools::Role::Main,
            transport: hotsheet_aitools::Transport::Pty,
            pid: None,
            started_at_ms: now_ms(),
        })
        .1
    };
    let conn_id = id.to_string();
    let host = state.host.clone();
    let pushes = state.session_pushes.clone();
    let events = state.clone();
    let worker = hotsheet_aitools::session_worker_id(tool, id);
    tokio::spawn(async move {
        let mut turn = TurnEnd::default();
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let alive = term.is_alive();
            if !alive {
                let removed = {
                    let mut r = registry.lock_or_recover();
                    r.unregister_if_generation(&conn_id, generation)
                };
                if removed {
                    super::provider_usage::forget_native_launch(
                        &events,
                        &conn_id,
                        term.native_profile(),
                    );
                    if session_messages::unregister(&pushes, &conn_id) {
                        // The project's primary may move to another session (HS2-DB2FQ2).
                        super::announce_session_push_gone(&events, &conn_id);
                    }
                    release_session_claims(host, worker).await;
                    announce_terminal_exit(&events, &conn_id);
                }
                // HS2-95SWQ4: an orchestrator's scheduler learns of the exit.
                crate::routes::orchestration_sessions::note_session_change(&events, &conn_id);
                break;
            }
            // HS2-2AN9C8: a Claude or Codex turn report outranks the byte inference.
            let busy = super::hook_busy_or(
                &events,
                &conn_id,
                matches!(term.activity(), hotsheet_terminals::Activity::Busy),
            );
            {
                let mut r = registry.lock_or_recover();
                if !r.is_generation(&conn_id, generation) {
                    break;
                }
                if busy {
                    r.note_activity(&conn_id, now_ms());
                } else {
                    r.set_idle(&conn_id);
                }
            }
            if turn.ended(busy, term.idle_since_ms()) {
                crate::routes::orchestration_sessions::note_session_change(&events, &conn_id);
            }
        }
    });
}

/// HS2-95SWQ4: tells the end of a turn from the busy feed: the first idle observation
/// after a busy one, and the first observation at all when it is idle (a session that
/// starts idle is at a safe point from then on).
///
/// HS2-NDX3WF: and an idle observation whose terminal stamped a newer finished turn
/// (`idle_since_ms`) than the last one seen. The feed is sampled, so a whole turn can
/// fall between two samples: a tool that started slowly read idle before it printed
/// anything, and its one turn (busy until its session API listened) ended before the
/// next sample. That turn end was the only event that retries a pending role prompt,
/// so the prompt was never delivered.
#[derive(Debug, Default)]
struct TurnEnd {
    last: Option<bool>,
    finished: Option<u64>,
}

impl TurnEnd {
    fn ended(&mut self, busy: bool, idle_since_ms: Option<u64>) -> bool {
        let newer = idle_since_ms.is_some() && idle_since_ms != self.finished;
        let ended = !busy && (self.last != Some(false) || newer);
        self.last = Some(busy);
        if idle_since_ms.is_some() {
            self.finished = idle_since_ms;
        }
        ended
    }
}

/// HS2-YZHAYR: how long a broker may stay unreachable before a watch stops following its
/// terminal. Claims are never released for an unreachable broker; their leases expire instead.
const BROKER_UNREACHABLE_GIVE_UP: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// The ordinary broker poll interval, and the cap of the backoff while it is unreachable.
const BROKER_POLL: std::time::Duration = std::time::Duration::from_millis(500);
const BROKER_RETRY_CAP: std::time::Duration = std::time::Duration::from_secs(10);

/// What one broker `Info` answer means for a watch (HS2-YZHAYR).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrokerStep {
    /// The terminal is alive: act on its info and poll again after [`BROKER_POLL`].
    Alive,
    /// The broker answered that the terminal is gone or no longer alive: the session ended.
    Ended,
    /// The broker could not be reached: the terminal may still run, so release nothing and
    /// ask again after this delay.
    Retry(std::time::Duration),
    /// Unreachable for [`BROKER_UNREACHABLE_GIVE_UP`]: stop watching without releasing.
    GiveUp,
}

/// Tells an exited terminal from a broker that merely cannot be reached (HS2-YZHAYR). Only an
/// answer from the broker ends a session; a failed request backs off and, after a long bound,
/// gives up without ending it.
#[derive(Debug, Default)]
struct BrokerReach {
    unreachable_since: Option<std::time::Instant>,
    misses: u32,
}

impl BrokerReach {
    fn observe<T>(
        &mut self,
        answer: &std::io::Result<Option<T>>,
        alive: impl Fn(&T) -> bool,
        now: std::time::Instant,
    ) -> BrokerStep {
        match answer {
            Ok(Some(info)) if alive(info) => {
                *self = Self::default();
                BrokerStep::Alive
            }
            Ok(_) => BrokerStep::Ended,
            Err(_) => {
                let since = *self.unreachable_since.get_or_insert(now);
                self.misses = self.misses.saturating_add(1);
                if now.saturating_duration_since(since) >= BROKER_UNREACHABLE_GIVE_UP {
                    BrokerStep::GiveUp
                } else {
                    let doubled =
                        BROKER_POLL.saturating_mul(1 << self.misses.min(8).saturating_sub(1));
                    BrokerStep::Retry(doubled.min(BROKER_RETRY_CAP))
                }
            }
        }
    }
}

/// The broker-mode counterpart of [`register_terminal_connection`] (HS2-ERT00F item 5): the
/// PTY lives in the broker, so the busy feed **polls the broker over the socket** (an `Info`
/// every 500ms, never the scrollback-carrying `Read`, HS2-7RRAA8) for the terminal's busy/idle
/// instead of reading an in-process `Terminal`. Ends
/// (and unregisters) when the terminal is gone (NotFound / not alive) or the broker is
/// unreachable.
fn register_broker_terminal_connection(
    state: &AppState,
    id: &str,
    tool: &str,
    project: &str,
    broker: terminal_broker::TerminalBroker,
    native_profile: Option<hotsheet_terminals::native_profile::NativeProfileLaunch>,
) {
    let registry = state.drive_registry();
    let generation = {
        let mut r = registry.lock_or_recover();
        r.register_tracked(hotsheet_aitools::Connection {
            id: id.to_string(),
            project: project.to_string(),
            tool: tool.to_string(),
            role: hotsheet_aitools::Role::Main,
            transport: hotsheet_aitools::Transport::Pty,
            pid: None,
            started_at_ms: now_ms(),
        })
        .1
    };
    let conn_id = id.to_string();
    let host = state.host.clone();
    let pushes = state.session_pushes.clone();
    let events = state.clone();
    let worker = hotsheet_aitools::session_worker_id(tool, id);
    tokio::spawn(async move {
        let mut turn = TurnEnd::default();
        let mut reach = BrokerReach::default();
        let mut delay = BROKER_POLL;
        loop {
            tokio::time::sleep(delay).await;
            delay = BROKER_POLL;
            let answer = broker.info(&conn_id).await;
            let step = reach.observe(&answer, |info| info.alive, std::time::Instant::now());
            match (answer, step) {
                // HS2-YZHAYR: an unreachable broker ends nothing yet; ask again with backoff.
                (_, BrokerStep::Retry(wait)) => delay = wait,
                (_, BrokerStep::GiveUp) => {
                    // Stop following a terminal we cannot observe, but keep its claims: the
                    // tool may still run, and the leases expire on their own.
                    tracing::warn!(id = %conn_id, "terminal broker unreachable; claims kept");
                    let removed = {
                        let mut r = registry.lock_or_recover();
                        r.unregister_if_generation(&conn_id, generation)
                    };
                    if removed {
                        super::provider_usage::forget_native_launch(
                            &events,
                            &conn_id,
                            native_profile.as_ref(),
                        );
                        if session_messages::unregister(&pushes, &conn_id) {
                            super::announce_session_push_gone(&events, &conn_id);
                        }
                    }
                    crate::routes::orchestration_sessions::note_session_change(&events, &conn_id);
                    break;
                }
                (Ok(Some(info)), BrokerStep::Alive) => {
                    // HS2-2AN9C8: a Claude or Codex turn report outranks the inference.
                    let busy = super::hook_busy_or(&events, &conn_id, info.busy);
                    {
                        let mut r = registry.lock_or_recover();
                        if !r.is_generation(&conn_id, generation) {
                            break;
                        }
                        if busy {
                            r.note_activity(&conn_id, now_ms());
                        } else {
                            r.set_idle(&conn_id);
                        }
                    }
                    if turn.ended(busy, info.idle_since_ms) {
                        crate::routes::orchestration_sessions::note_session_change(
                            &events, &conn_id,
                        );
                    }
                }
                // The broker answered: the terminal is gone or exited → stop + unregister.
                _ => {
                    let removed = {
                        let mut r = registry.lock_or_recover();
                        r.unregister_if_generation(&conn_id, generation)
                    };
                    if removed {
                        super::provider_usage::forget_native_launch(
                            &events,
                            &conn_id,
                            native_profile.as_ref(),
                        );
                        if session_messages::unregister(&pushes, &conn_id) {
                            // The project's primary may move to another session (HS2-DB2FQ2).
                            super::announce_session_push_gone(&events, &conn_id);
                        }
                        release_session_claims(host, worker).await;
                        announce_terminal_exit(&events, &conn_id);
                    }
                    // HS2-95SWQ4: an orchestrator's scheduler learns of the exit.
                    crate::routes::orchestration_sessions::note_session_change(&events, &conn_id);
                    break;
                }
            }
        }
    });
}

/// Wake subscribed clients when an AI PTY closes so a failed launch's retained
/// diagnostic tab appears without client network polling (HS2-JRQG1T).
fn announce_terminal_exit(state: &AppState, id: &str) {
    // HS2-H3S7YQ: an exited terminal's feedback-primary choice ends with it.
    super::signals::forget_feedback_primary(state, id);
    // HS2-NEHY0F: a ticket terminal's prompt that never got delivered ends with it.
    crate::routes::ticket_terminals::forget(state, id);
    state.emit(crate::ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_exited".into(),
        id: id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// Release every claim an ended AI session's worker still holds in any hosted store: the
/// safety net for a session that stopped without releasing (HS2-1VAW1C). The store watcher
/// reindexes and announces the released tickets like any other write.
pub(crate) async fn release_session_claims(host: multistore::StoreHost, worker: String) {
    let _ =
        tokio::task::spawn_blocking(move || release_session_claims_blocking(&host, &worker)).await;
}

/// The blocking body of [`release_session_claims`], for callers already off the async runtime
/// (a chat drive's turn thread). Returns the released ticket slugs.
pub(crate) fn release_session_claims_blocking(
    host: &multistore::StoreHost,
    worker: &str,
) -> Vec<String> {
    let mut released = Vec::new();
    for (id, _) in host.locations() {
        let Some(entry) = host.get(&id) else {
            continue;
        };
        match ops::release_worker_automatically(&entry.store, now(), worker) {
            Ok(tickets) => released.extend(tickets.into_iter().map(|ticket| ticket.slug)),
            Err(error) => {
                tracing::warn!(worker, store = %id, %error, "releasing worker claims failed")
            }
        }
    }
    if !released.is_empty() {
        tracing::info!(worker, tickets = %released.join(", "), "released claims left by worker");
    }
    released
}

/// The worker id of a shell or command terminal's session. A user may start an AI tool in it
/// by hand; the tool claims with this id and the server releases it when the terminal ends
/// (HS2-RXWXQ8).
pub(crate) fn terminal_session_worker_id(terminal_id: &str) -> String {
    hotsheet_aitools::session_worker_id("terminal", terminal_id)
}

/// Tracks a shell terminal's foreground command so its session claims are released when a
/// program the user started there (such as an AI tool) exits back to the prompt, while the shell
/// stays open (HS2-WQQYT1).
#[derive(Debug, Default)]
struct ForegroundCommand {
    running: bool,
}

impl ForegroundCommand {
    /// Record the latest observation; `true` when a running command just finished. An unknown
    /// observation (`None`) changes nothing.
    fn finished(&mut self, observed: Option<bool>) -> bool {
        let Some(running) = observed else {
            return false;
        };
        let finished = self.running && !running;
        self.running = running;
        finished
    }
}

/// Release a shell or command terminal's session claims when its foreground command finishes
/// and once its in-process PTY exits.
fn watch_terminal_session_exit(
    state: &AppState,
    term: std::sync::Arc<hotsheet_terminals::Terminal>,
    worker: String,
) {
    let host = state.host.clone();
    tokio::spawn(async move {
        let mut foreground = ForegroundCommand::default();
        while term.is_alive() {
            if foreground.finished(term.foreground_command_running()) {
                release_session_claims(host.clone(), worker.clone()).await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        release_session_claims(host, worker).await;
    });
}

/// The broker-mode counterpart of [`watch_terminal_session_exit`]: poll the broker until the
/// terminal is gone, not alive, or the broker is unreachable, then release the claims.
fn watch_broker_terminal_session_exit(
    state: &AppState,
    id: &str,
    worker: String,
    broker: terminal_broker::TerminalBroker,
) {
    let host = state.host.clone();
    let id = id.to_string();
    tokio::spawn(async move {
        let mut foreground = ForegroundCommand::default();
        let mut reach = BrokerReach::default();
        let mut delay = BROKER_POLL;
        loop {
            tokio::time::sleep(delay).await;
            delay = BROKER_POLL;
            let answer = broker.info(&id).await;
            match (
                reach.observe(&answer, |info| info.alive, std::time::Instant::now()),
                answer,
            ) {
                (BrokerStep::Alive, Ok(Some(info))) => {
                    if foreground.finished(info.foreground_command) {
                        release_session_claims(host.clone(), worker.clone()).await;
                    }
                }
                // HS2-YZHAYR: only the broker's own answer ends the session.
                (BrokerStep::Retry(wait), _) => delay = wait,
                (BrokerStep::GiveUp, _) => {
                    tracing::warn!(%id, "terminal broker unreachable; session claims kept");
                    return;
                }
                _ => break,
            }
        }
        release_session_claims(host, worker).await;
    });
}

/// Release the claims of chat drives the previous server run left open: drives live only in
/// server memory, so their tool sessions ended with it (HS2-VFXEF4). Each drive's store is
/// opened directly because a project's store may not be hosted yet. Returns the released slugs.
pub async fn release_orphaned_drive_sessions(state: &AppState) -> Vec<String> {
    let Some(cleanup) = spawn_orphaned_drive_claim_cleanup(state) else {
        return Vec::new();
    };
    cleanup.await.unwrap_or_default()
}

/// Start old chat-drive cleanup without holding the listener's startup path.
#[must_use]
pub fn spawn_orphaned_drive_claim_cleanup(
    state: &AppState,
) -> Option<tokio::task::JoinHandle<Vec<String>>> {
    let before = time::OffsetDateTime::now_utc();
    let orphaned = state.client_drives.take_orphaned_drives();
    if orphaned.is_empty() {
        return None;
    }
    let drives = state.client_drives.clone();
    let state = state.clone();
    Some(tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || {
            release_orphaned_drive_claims(&state, orphaned, before)
        })
        .await;
        // A panic or interrupted worker must not leave requests waiting on a
        // vanished cleanup task. Unprocessed catalog records remain recoverable.
        drives.stop_orphaned_drive_cleanup();
        match result {
            Ok(released) => released,
            Err(error) => {
                tracing::warn!(%error, "orphaned chat drive recovery stopped");
                Vec::new()
            }
        }
    }))
}

fn release_orphaned_drive_claims(
    state: &AppState,
    orphaned: Vec<crate::client_drive::LiveDrive>,
    before: time::OffsetDateTime,
) -> Vec<String> {
    use std::collections::{BTreeMap, HashMap, HashSet};
    use std::time::Instant;

    let mut stores = BTreeMap::<_, HashSet<_>>::new();
    for drive in orphaned {
        stores
            .entry(drive.store_path)
            .or_default()
            .insert(drive.worker_id);
    }
    let mut remaining = HashMap::new();
    for workers in stores.values() {
        for worker in workers {
            *remaining.entry(worker.clone()).or_insert(0usize) += 1;
        }
    }
    let mut pending = HashSet::new();
    let mut released = Vec::new();
    for (path, workers) in stores {
        if state.is_stopping() {
            break;
        }
        let opening = Instant::now();
        let store = FsStore::open(&path);
        let open_ms = opening.elapsed().as_millis() as u64;
        let result = store.map_err(ops::OpError::from).and_then(|store| {
            ops::release_startup_worker_claims(&store, &workers, before, || state.is_stopping())
        });
        match result {
            Ok(report) => {
                tracing::info!(
                    workers = workers.len(),
                    scanned_tickets = report.scanned,
                    released_claims = report.released.len(),
                    pending_workers = report.pending_workers.len(),
                    open_ms,
                    scan_ms = report.scan_time.as_millis() as u64,
                    release_ms = report.release_time.as_millis() as u64,
                    backend_ms = report.backend_time.as_millis() as u64,
                    "orphaned chat drive claim recovery finished for store"
                );
                if let Some(error) = report.first_error {
                    tracing::warn!(%error, "releasing an orphaned chat drive claim failed");
                }
                released.extend(report.released.into_iter().map(|ticket| ticket.slug));
                pending.extend(report.pending_workers);
            }
            Err(error) => {
                tracing::warn!(workers = workers.len(), open_ms, %error, "orphaned chat drive claim recovery failed");
                pending.extend(workers.iter().cloned());
            }
        }
        for worker in workers {
            let count = remaining.get_mut(&worker).expect("counted cleanup worker");
            *count -= 1;
            if *count == 0 {
                state
                    .client_drives
                    .finish_orphaned_drive(&worker, !pending.contains(&worker));
            }
        }
    }
    released
}

/// The bound on each detached-broker round trip server startup makes before its listener binds
/// (HS2-RSRATT). A broker that accepts but does not answer in time costs one startup pass of
/// [`resume_broker_terminal_sessions`] or [`prune_orphaned_terminal_names`], never the bind.
/// Opening a surviving AI terminal before that resume ran bounds its push restore the same way.
pub const BROKER_RESUME_CALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// After a restart, resume the session monitors of terminals that survived in the broker: an
/// AI terminal gets its busy feed and exit release back, a shell terminal its exit release.
/// Terminals from a broker too old to report a worker id keep relying on lease expiry.
/// Each broker round trip is bounded by [`BROKER_RESUME_CALL_LIMIT`].
pub async fn resume_broker_terminal_sessions(state: &AppState) {
    resume_broker_terminal_sessions_within(state, BROKER_RESUME_CALL_LIMIT).await;
}

/// [`resume_broker_terminal_sessions`] with each broker round trip bounded by `limit`
/// (HS2-RSRATT). A `List` past the bound skips the resume, as an unreachable broker does;
/// those sessions keep relying on lease expiry. A `PushInfo` past it skips that push restore.
pub async fn resume_broker_terminal_sessions_within(state: &AppState, limit: std::time::Duration) {
    let Some(broker) = state.terminal_broker.clone() else {
        return;
    };
    let terminals = match broker
        .call_within(hotsheet_terminals::BrokerRequest::List, limit)
        .await
    {
        Ok(hotsheet_terminals::BrokerResponse::List { terminals }) => terminals,
        Ok(_) => return,
        Err(error) => {
            tracing::warn!(%error, "resuming broker terminal sessions skipped");
            return;
        }
    };
    let alive: Vec<String> = terminals
        .iter()
        .filter(|info| info.alive)
        .map(|info| info.id.clone())
        .collect();
    // Keep recording the Claude and Codex usage of sessions that outlived the server
    // (HS2-SSMDQ1, HS2-H8BZGY).
    let resume_state = state.clone();
    let _ = tokio::task::spawn_blocking(move || {
        super::claude_usage::resume_claude_usage_follows(&resume_state, &alive);
        super::codex_watch::resume_codex_session_watches(&resume_state, &alive);
    })
    .await;
    for info in terminals.into_iter().filter(|info| info.alive) {
        let Some(worker) = info.worker else {
            continue;
        };
        let tool = worker
            .strip_suffix(&format!("-{}", info.id))
            .filter(|tool| !tool.is_empty());
        match (info.kind, tool) {
            (hotsheet_terminals::TerminalKind::Ai, Some(tool)) => {
                let project = terminal_project_for_cwd(state, info.cwd.as_deref());
                register_broker_terminal_connection(
                    state,
                    &info.id,
                    tool,
                    &project,
                    broker.clone(),
                    info.native_profile.clone(),
                );
                restore_broker_push(state, &info.id, &broker, limit).await;
            }
            _ => watch_broker_terminal_session_exit(state, &info.id, worker, broker.clone()),
        }
    }
}

async fn restore_broker_push(
    state: &AppState,
    id: &str,
    broker: &terminal_broker::TerminalBroker,
    limit: std::time::Duration,
) {
    match broker
        .call_within(
            hotsheet_terminals::BrokerRequest::PushInfo { id: id.to_string() },
            limit,
        )
        .await
    {
        Ok(hotsheet_terminals::BrokerResponse::PushInfo { push }) => {
            session_messages::restore_broker_push(state, id, push);
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(%id, %error, "restoring a terminal's push state skipped"),
    }
}

/// Forget saved tab names of terminals that no longer exist (HS2-8A0FYR). Run at server startup,
/// after the broker (if any) is attached: a terminal that vanished without `DELETE
/// /terminals/{id}` — the in-process manager lost it in a restart, or the broker crashed and a
/// fresh one was spawned — must not lend its name to a later terminal reusing the id. Pruning
/// needs an authoritative live list, so an unreachable broker skips it rather than wiping every
/// name; `GET /terminals` never prunes. Returns the pruned ids. The broker's `List` is bounded
/// by [`BROKER_RESUME_CALL_LIMIT`].
pub async fn prune_orphaned_terminal_names(state: &AppState) -> Vec<String> {
    prune_orphaned_terminal_names_within(state, BROKER_RESUME_CALL_LIMIT).await
}

/// [`prune_orphaned_terminal_names`] with the broker's `List` bounded by `limit`
/// (HS2-RSRATT). A broker that does not answer in time is treated as unreachable: nothing is
/// pruned.
pub async fn prune_orphaned_terminal_names_within(
    state: &AppState,
    limit: std::time::Duration,
) -> Vec<String> {
    let live: Vec<String> = if let Some(broker) = &state.terminal_broker {
        match broker
            .call_within(hotsheet_terminals::BrokerRequest::List, limit)
            .await
        {
            Ok(hotsheet_terminals::BrokerResponse::List { terminals }) => {
                terminals.into_iter().map(|info| info.id).collect()
            }
            Ok(_) => return Vec::new(),
            Err(error) => {
                tracing::warn!(%error, "pruning saved terminal names skipped");
                return Vec::new();
            }
        }
    } else {
        state
            .terminals
            .list()
            .into_iter()
            .map(|key| key.1)
            .collect()
    };
    match terminal_names::retain_live(&Settings::new(state.store.root()), &live) {
        Ok(pruned) => pruned,
        Err(error) => {
            tracing::warn!(%error, "pruning saved terminal names failed");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod broker_reach_tests {
    use super::{
        BROKER_POLL, BROKER_RETRY_CAP, BROKER_UNREACHABLE_GIVE_UP, BrokerReach, BrokerStep,
    };
    use std::time::{Duration, Instant};

    fn down() -> std::io::Result<Option<bool>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "socket",
        ))
    }

    /// HS2-YZHAYR: only the broker's own answer ends a session. An unreachable broker backs
    /// off without ending it, recovers when it answers again, and gives up after the bound
    /// without ending it; a later outage starts its own window.
    #[test]
    fn hs2_yzhayr_an_unreachable_broker_never_ends_the_session() {
        let mut reach = BrokerReach::default();
        let start = Instant::now();
        let alive = |info: &bool| *info;
        assert_eq!(
            reach.observe(&Ok(Some(true)), alive, start),
            BrokerStep::Alive
        );
        let waits: Vec<_> = (0..7)
            .map(|n| reach.observe(&down(), alive, start + Duration::from_secs(n)))
            .collect();
        assert_eq!(waits[0], BrokerStep::Retry(BROKER_POLL));
        assert_eq!(waits[1], BrokerStep::Retry(BROKER_POLL * 2));
        assert_eq!(
            waits[6],
            BrokerStep::Retry(BROKER_RETRY_CAP),
            "the backoff is capped"
        );
        // The broker answers again: alive resets the outage.
        assert_eq!(
            reach.observe(&Ok(Some(true)), alive, start + Duration::from_secs(8)),
            BrokerStep::Alive
        );
        let again = start + Duration::from_secs(9);
        assert_eq!(
            reach.observe(&down(), alive, again),
            BrokerStep::Retry(BROKER_POLL)
        );
        assert_eq!(
            reach.observe(
                &down(),
                alive,
                again + BROKER_UNREACHABLE_GIVE_UP - Duration::from_millis(1)
            ),
            BrokerStep::Retry(BROKER_POLL * 2)
        );
        assert_eq!(
            reach.observe(&down(), alive, again + BROKER_UNREACHABLE_GIVE_UP),
            BrokerStep::GiveUp,
            "the bound runs from the start of this outage"
        );
        // A broker that answers "gone" or "not alive" ends the session at once.
        assert_eq!(
            BrokerReach::default().observe(&Ok(None::<bool>), alive, start),
            BrokerStep::Ended
        );
        assert_eq!(
            BrokerReach::default().observe(&Ok(Some(false)), alive, start),
            BrokerStep::Ended
        );
    }
}

#[cfg(test)]
mod foreground_command_tests {
    use super::ForegroundCommand;

    #[test]
    fn a_finish_is_a_running_to_idle_transition_only() {
        let mut fg = ForegroundCommand::default();
        assert!(!fg.finished(Some(false)), "idle at the prompt");
        assert!(!fg.finished(None), "unknown changes nothing");
        assert!(!fg.finished(Some(true)), "a command starts");
        assert!(!fg.finished(Some(true)), "still running");
        assert!(!fg.finished(None), "a missed observation keeps it running");
        assert!(fg.finished(Some(false)), "back at the prompt: finished");
        assert!(!fg.finished(Some(false)), "reported once");
        assert!(!fg.finished(Some(true)));
        assert!(fg.finished(Some(false)), "a later command finishes too");
    }
}

#[cfg(test)]
mod terminal_history_tests {
    use super::{
        shell_command_args, shell_history_environment, shell_history_environment_with_startup_dir,
    };

    /// HS2-FQEESP: terminal history is rooted at the state's injected machine home, so two
    /// states in one process never share (or touch the real) `~/.hotsheet2` history.
    #[test]
    fn terminal_history_lives_under_the_injected_machine_home() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = hotsheet_ticketing::FsStore::init(
            store_dir.path(),
            &hotsheet_ticketing::StoreMetadata::new("HS"),
        )
        .unwrap();
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let state = super::AppState::new(store, "secret".into()).unwrap();
        let state_a = state.clone().with_machine_home(home_a.path());
        let state_b = state.with_machine_home(home_b.path());
        let req: super::OpenTerminalReq = serde_json::from_str("{}").unwrap();
        for (state, home) in [(&state_a, home_a.path()), (&state_b, home_b.path())] {
            let env =
                super::terminal_shell_history_only_env(state, &req, "term-1", "fixture-tools/bash")
                    .unwrap();
            let histfile = &env.iter().find(|(key, _)| key == "HISTFILE").unwrap().1;
            assert!(
                std::path::Path::new(histfile).starts_with(home.join("terminal-history")),
                "{histfile} must live under {}",
                home.display()
            );
        }
    }

    #[test]
    fn shell_command_uses_the_platform_shell_command_boundary() {
        let args = shell_command_args("npm run lint", "/fixture-tools/zsh");
        // The terminal keeps running after the command so its output stays visible (HS2-2BKPGK):
        // Windows uses /K (not /C), POSIX runs the command then execs an interactive login shell.
        #[cfg(windows)]
        assert_eq!(args, ["/D", "/S", "/K", "npm run lint"]);
        #[cfg(not(windows))]
        assert_eq!(args, ["-lc", "npm run lint\nexec '/fixture-tools/zsh' -il"]);
    }

    #[test]
    fn isolates_bash_and_zsh_by_project_and_terminal_with_restart_stable_paths() {
        let home = tempfile::tempdir().unwrap();
        let project_a = home.path().join("project-a");
        let project_b = home.path().join("project-b");
        let bash_a =
            shell_history_environment(home.path(), &project_a, "one", "fixture-tools/bash", false)
                .unwrap();
        let bash_again =
            shell_history_environment(home.path(), &project_a, "one", "fixture-tools/bash", false)
                .unwrap();
        let bash_other_terminal =
            shell_history_environment(home.path(), &project_a, "two", "fixture-tools/bash", false)
                .unwrap();
        let bash_other_project =
            shell_history_environment(home.path(), &project_b, "one", "fixture-tools/bash", false)
                .unwrap();
        let startup = home.path().join("original-zdotdir");
        std::fs::create_dir(&startup).unwrap();
        std::fs::write(
            startup.join(".zshrc"),
            "export HS2_HISTORY_TEST_STARTUP=loaded\n",
        )
        .unwrap();
        let zsh = shell_history_environment_with_startup_dir(
            home.path(),
            &project_a,
            "one",
            "fixture-tools/zsh",
            false,
            Some(&startup),
        )
        .unwrap();
        assert_eq!(bash_a, bash_again);
        assert_ne!(bash_a, bash_other_terminal);
        assert_ne!(bash_a, bash_other_project);
        assert!(bash_a[0].1.ends_with("bash_history"));
        assert!(
            zsh.iter()
                .any(|(key, value)| key == "HISTFILE" && value.ends_with("zsh_history"))
        );
        assert!(
            zsh.iter()
                .any(|(key, value)| key == "SHELL_SESSIONS_DISABLE" && value == "1")
        );
        let zdotdir = zsh.iter().find(|(key, _)| key == "ZDOTDIR").unwrap();
        assert!(std::path::Path::new(&zdotdir.1).join(".zshrc").is_file());
        assert!(
            std::fs::read_to_string(std::path::Path::new(&zdotdir.1).join(".zshrc"))
                .unwrap()
                .contains(&format!("source '{}'", startup.join(".zshrc").display()))
        );
        // The pure environment assertions above also run on Windows. The generated POSIX
        // wrapper can only be executed by a real Zsh on Unix.
        #[cfg(unix)]
        let zsh_program = std::path::Path::new("/bin/zsh");
        #[cfg(unix)]
        if zsh_program.is_file() {
            let histfile = &zsh.iter().find(|(key, _)| key == "HISTFILE").unwrap().1;
            // Source our wrapper explicitly; an interactive login shell loads machine/user
            // startup code and can stall this otherwise isolated history assertion.
            let output = std::process::Command::new(zsh_program)
                .args([
                    "-fc",
                    "source \"$ZDOTDIR/.zshrc\"; print -r -- $HISTFILE; print -r -- $HS2_HISTORY_TEST_STARTUP",
                ])
                .envs(zsh.iter().cloned())
                .output()
                .unwrap();
            let printed = String::from_utf8_lossy(&output.stdout);
            assert_eq!(
                printed.lines().collect::<Vec<_>>(),
                [histfile.as_str(), "loaded"]
            );
        }
        assert!(
            std::path::Path::new(&bash_a[0].1)
                .parent()
                .unwrap()
                .is_dir()
        )
    }
    #[test]
    fn gives_fish_a_stable_isolated_session_and_supports_global_opt_out() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("project");
        let fish = shell_history_environment(
            home.path(),
            &project,
            "terminal-1",
            "fixture-tools/fish",
            false,
        )
        .unwrap();
        assert_eq!(fish[0].0, "fish_history");
        assert!(fish[0].1.starts_with("hotsheet_"));
        assert!(
            shell_history_environment(
                home.path(),
                &project,
                "terminal-1",
                "fixture-tools/zsh",
                true
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            shell_history_environment(home.path(), &project, "terminal-1", "python", false)
                .unwrap()
                .is_empty()
        )
    }
}

#[cfg(test)]
mod turn_end_tests {
    use super::TurnEnd;

    /// HS2-95SWQ4: a turn ends once per busy stretch, and a session first seen idle
    /// counts as having ended one, so a scheduler is woken exactly when a safe point
    /// may have been reached and never for a session that stays as it was.
    #[test]
    fn hs2_95swq4_a_turn_ends_once_per_busy_stretch() {
        for (feed, expected) in [
            (&[false][..], &[true][..]),
            (&[true], &[false]),
            (&[false, false, false], &[true, false, false]),
            (&[true, true, false, false], &[false, false, true, false]),
            (
                &[true, false, true, false, false, true],
                &[false, true, false, true, false, false],
            ),
        ] {
            let mut turn = TurnEnd::default();
            let ended: Vec<bool> = feed.iter().map(|busy| turn.ended(*busy, None)).collect();
            assert_eq!(ended, expected, "{feed:?}");
        }
    }

    /// HS2-NDX3WF: a turn that fell wholly between two samples still ends one: the
    /// second idle sample carries a newer finished-turn stamp. The same stamp again, a
    /// stamp seen while busy, or no stamp at all ends nothing more; a later turn ends
    /// again, whether its busy stretch was sampled or not.
    #[test]
    fn hs2_ndx3wf_a_turn_between_two_samples_still_ends_one() {
        type Sample = (bool, Option<u64>);
        for (feed, expected) in [
            // Read idle before the tool printed, then idle after its whole first turn.
            (
                &[(false, Some(10)), (false, Some(40))][..],
                &[true, true][..],
            ),
            // The same stamp again is the same turn.
            (
                &[(false, Some(10)), (false, Some(40)), (false, Some(40))],
                &[true, true, false],
            ),
            // A sampled busy stretch ends once, by its state and its stamp alike.
            (
                &[
                    (false, Some(10)),
                    (true, None),
                    (false, Some(40)),
                    (false, Some(40)),
                ],
                &[true, false, true, false],
            ),
            // A stamp that moved while a hook still reports busy is that turn's end.
            (
                &[(false, Some(10)), (true, Some(40)), (false, Some(40))],
                &[true, false, true],
            ),
            // Two unsampled turns, then a sampled one: each ends once.
            (
                &[
                    (false, Some(10)),
                    (false, Some(40)),
                    (false, Some(90)),
                    (true, None),
                    (false, Some(120)),
                ],
                &[true, true, true, false, true],
            ),
            // No stamp (a broker that does not report one) keeps the state rule only.
            (
                &[(false, None), (false, None), (false, Some(5))],
                &[true, false, true],
            ),
        ] {
            let mut turn = TurnEnd::default();
            let ended: Vec<bool> = feed
                .iter()
                .map(|(busy, stamp): &Sample| turn.ended(*busy, *stamp))
                .collect();
            assert_eq!(ended, expected, "{feed:?}");
        }
    }
}

#[cfg(all(test, unix))]
mod checkout_permission_launch_tests {
    use super::terminal_permission_identity;
    use hotsheet_sync::LockExt;
    use std::os::fd::AsRawFd;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// HS2-55P61R: a terminal launch never waits on a checkout permission vault that is
    /// busy, for example behind an OS keychain access prompt. The vault still loads in
    /// the background once it is free.
    #[test]
    fn hs2_55p61r_launch_does_not_wait_on_a_busy_checkout_vault() {
        hotsheet_aitools::enable_test_permission_vault();
        let home = tempfile::tempdir().unwrap();
        let store_dir = home.path().join("store");
        let store = hotsheet_ticketing::FsStore::init_git(
            &store_dir,
            &hotsheet_ticketing::StoreMetadata::new("HS"),
        )
        .unwrap();
        let rules = home.path().join("permissions").join("rules.json");
        let state = crate::AppState::new(store, "synthetic-secret".into())
            .unwrap()
            .with_machine_home(home.path())
            .with_checkout_registry(home.path().join("checkouts.json"))
            .with_permission_rules(&rules);
        let root = home.path().join("checkout");
        std::fs::create_dir_all(&root).unwrap();
        let checkout = state
            .checkout_registry
            .register(&root, None, None, vec![store_dir])
            .unwrap();
        let identity = checkout.permission_identity();

        // Another vault user holds this checkout vault's lock.
        let lock_path = rules.with_file_name(format!("checkout-{}.json.lock", checkout.id));
        let held = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .unwrap();
        // SAFETY: flock on an owned, open descriptor.
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);

        let (done, launched) = mpsc::channel();
        let launching = state.clone();
        let cwd = root.display().to_string();
        std::thread::spawn(move || {
            done.send(terminal_permission_identity(&launching, Some(&cwd)))
                .unwrap()
        });
        assert_eq!(
            launched.recv_timeout(Duration::from_secs(10)).unwrap(),
            identity,
            "the launch waited on the busy vault"
        );
        assert!(
            !state
                .permission_rule_paths
                .lock_or_recover()
                .contains_key(&identity)
        );

        drop(held);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !state
            .permission_rule_paths
            .lock_or_recover()
            .contains_key(&identity)
        {
            assert!(Instant::now() < deadline, "the checkout vault never loaded");
            std::thread::yield_now();
        }
    }
}
