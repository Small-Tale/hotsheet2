//! Permission round-trip routes (HS2-9R9YZW).

use crate::api_error::ApiError;
use crate::routes::checkout_tickets::checkout_source_for_create;
use crate::routes::launch_provider_order;
use crate::routes::project_tools::checkout_settings;
use crate::routes::terminals::{
    TerminalAiConnectionReq, TerminalHookSource, connect_terminal_ai,
    emit_permission_rules_changed, release_session_claims, release_session_claims_blocking,
};
use crate::{AppState, ai_tool_discovery, client_drive, multistore, now, turn_stream};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hotsheet_model::Ulid;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::permission_automation::{self, PermissionAutomation};
use hotsheet_ticketing::{FsStore, Settings};
use serde::{Deserialize, Serialize};
use std::path::Path as FsPath;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Serialize)]
pub(crate) struct PermissionAutomationResponse {
    configured: bool,
    #[serde(flatten)]
    value: PermissionAutomation,
}

/// HS2-QAGSJK: the project-local setting survives browser site-data clearing.
pub(crate) async fn get_checkout_permission_automation(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<PermissionAutomationResponse>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let stored = settings
        .get(
            permission_automation::SETTING,
            hotsheet_ticketing::Scope::Local,
        )
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let configured = stored.is_some();
    let value = stored
        .and_then(|raw| permission_automation::parse(raw).ok())
        .unwrap_or_default();
    Ok(Json(PermissionAutomationResponse { configured, value }))
}

pub(crate) async fn put_checkout_permission_automation(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(value): Json<PermissionAutomation>,
) -> Result<Json<PermissionAutomationResponse>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    permission_automation::save(&settings, value)
        .map_err(|error| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    Ok(Json(PermissionAutomationResponse {
        configured: true,
        value,
    }))
}

pub(crate) async fn migrate_checkout_permission_automation(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(value): Json<PermissionAutomation>,
) -> Result<Json<PermissionAutomationResponse>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    permission_automation::migrate_if_absent(&settings, value)
        .map_err(|error| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    let stored = permission_automation::configured(&settings)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(Json(PermissionAutomationResponse {
        configured: stored.is_some(),
        value: stored.unwrap_or_default(),
    }))
}

#[derive(Deserialize)]
pub(crate) struct LegacyPermissionQuery {
    source: String,
}

#[derive(Serialize)]
pub(crate) struct LegacyPermissionPreview {
    checkout: String,
    project_name: String,
    source: String,
    count: usize,
}

#[derive(Deserialize)]
pub(crate) struct LegacyPermissionDiscardRequest {
    source: String,
    confirm: bool,
}

#[derive(Serialize)]
pub(crate) struct LegacyPermissionDiscardOutcome {
    discarded: usize,
}

#[derive(Serialize)]
pub(crate) struct LegacyPermissionHost {
    hosted: bool,
}

pub(crate) async fn probe_checkout_legacy_permission_host(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(query): Query<LegacyPermissionQuery>,
) -> Result<Json<LegacyPermissionHost>, ApiError> {
    legacy_permission_host(&state, &reference, &query.source, false)
}

/// A verified Git source's checkout, legacy vault path and source locator. The locator is
/// resolved here once, with the checkout, so callers never re-resolve it (HS2-GSW2AA).
struct LegacyPermissionSource {
    checkout: hotsheet_ticketing::checkouts::Checkout,
    vault: std::path::PathBuf,
    locator: String,
}

fn legacy_permission_source(
    state: &AppState,
    reference: &str,
    source_id: &str,
) -> Result<LegacyPermissionSource, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(|error| ApiError::new(StatusCode::NOT_FOUND, error.to_string()))?;
    let store = checkout
        .verified_git_source(source_id)
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.to_string()))?;
    let locator = checkout
        .source(source_id)
        .map(|source| source.locator.clone())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "ticket source is not linked to this project",
            )
        })?;
    let paths = state.permission_rule_paths.lock_or_recover();
    let source = crate::watcher::same_path(store.root(), state.store.root())
        .then(|| paths.get("").cloned())
        .flatten()
        .or_else(|| {
            paths
                .iter()
                .find(|(project, path)| {
                    !project.is_empty()
                        && !project.starts_with("checkout:")
                        && crate::watcher::same_path(FsPath::new(project), store.root())
                        && path.is_file()
                })
                .map(|(_, path)| path.clone())
        })
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "linked Git source is not hosted by this server",
            )
        })?;
    if !source.is_file() {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "legacy permission vault missing",
        ));
    }
    Ok(LegacyPermissionSource {
        checkout,
        vault: source,
        locator,
    })
}

/// Withdraw source-scoped cached grants before a headless caller deletes the vault.
/// The caller sends this to every live machine host, including hosts whose primary
/// store is unrelated to the selected source (HS2-54EBK3).
pub(crate) async fn invalidate_checkout_legacy_permissions(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(body): Json<LegacyPermissionQuery>,
) -> Result<Json<LegacyPermissionHost>, ApiError> {
    legacy_permission_host(&state, &reference, &body.source, true)
}

fn legacy_permission_host(
    state: &AppState,
    reference: &str,
    source_id: &str,
    invalidate: bool,
) -> Result<Json<LegacyPermissionHost>, ApiError> {
    if state.permission_rules_loading.load(Ordering::Acquire) {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "permission rules still loading",
        ));
    }
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(|error| ApiError::new(StatusCode::NOT_FOUND, error.to_string()))?;
    let store = checkout
        .verified_git_source(source_id)
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.to_string()))?;
    let paths = state.permission_rule_paths.lock_or_recover();
    let source = paths.iter().find_map(|(project, path)| {
        (!project.is_empty()
            && !project.starts_with("checkout:")
            && crate::watcher::same_path(FsPath::new(project), store.root()))
        .then(|| path.clone())
    });
    let aliases = source.as_ref().map(|source| {
        paths
            .iter()
            .filter(|(project, path)| {
                !project.starts_with("checkout:") && crate::watcher::same_path(path, source)
            })
            .map(|(project, _)| project.clone())
            .collect::<Vec<_>>()
    });
    drop(paths);
    if let Some(aliases) = aliases {
        if invalidate {
            for alias in aliases {
                state.permissions.drop_durable_rules_for_project(&alias);
                emit_permission_rules_changed(state, &alias);
            }
        }
        Ok(Json(LegacyPermissionHost { hosted: true }))
    } else {
        Ok(Json(LegacyPermissionHost { hosted: false }))
    }
}

fn peer_discard_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "another Hot Sheet host may cache these answers; retry when all hosts are available",
    )
}

type PermissionHost = (u32, String, String);

fn live_permission_hosts(state: &AppState) -> Result<Vec<PermissionHost>, ApiError> {
    let registry = state.instance_registry();
    let entries = match std::fs::read_dir(registry.dir()) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return if state.instance.lock_or_recover().is_some() {
                Err(peer_discard_unavailable())
            } else {
                Ok(Vec::new())
            };
        }
        Err(_) => return Err(peer_discard_unavailable()),
    };
    let mut hosts = Vec::new();
    for entry in entries {
        let path = entry.map_err(|_| peer_discard_unavailable())?.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let record: crate::lifecycle::InstanceInfo = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or_else(peer_discard_unavailable)?;
        let store = FsPath::new(&record.store_path);
        if registry.instance_path(store) != path
            || registry.find_instance(store).as_ref() != Some(&record)
        {
            return Err(peer_discard_unavailable());
        }
        let host = (record.pid, record.url, record.secret.into_inner());
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    hosts.sort();
    if let Some(own) = state.instance.lock_or_recover().as_ref() {
        let identity = (
            std::process::id(),
            own.url.clone(),
            own.secret.expose().to_owned(),
        );
        if !hosts.contains(&identity) {
            return Err(peer_discard_unavailable());
        }
    } else if !hosts.is_empty() {
        return Err(peer_discard_unavailable());
    }
    Ok(hosts)
}

fn invalidate_peer_legacy_permissions(
    state: &AppState,
    checkout_id: &str,
    source_id: &str,
) -> Result<(), ApiError> {
    let hosts = live_permission_hosts(state)?;
    let own = state.instance.lock_or_recover().as_ref().map(|meta| {
        (
            std::process::id(),
            meta.url.clone(),
            meta.secret.expose().to_owned(),
        )
    });
    let body = serde_json::json!({"source": source_id}).to_string();
    for (_, url, secret) in hosts.iter().filter(|host| Some(*host) != own.as_ref()) {
        let endpoint = format!(
            "{}/checkouts/{checkout_id}/permissions/legacy/invalidate",
            url.trim_end_matches('/')
        );
        let response = hotsheet_http::agent()
            .post(&endpoint)
            .header("X-Hotsheet-Secret", secret)
            .header("Content-Type", "application/json")
            .config()
            .timeout_global(Some(std::time::Duration::from_secs(10)))
            .build()
            .send(&body)
            .map_err(|_| peer_discard_unavailable())?;
        let response: serde_json::Value =
            serde_json::from_reader(response.into_body().into_reader())
                .map_err(|_| peer_discard_unavailable())?;
        if response["hosted"].as_bool() != Some(false) {
            return Err(peer_discard_unavailable());
        }
    }
    if live_permission_hosts(state)? != hosts {
        return Err(peer_discard_unavailable());
    }
    Ok(())
}

/// Count the old answers for one verified Git source without exposing action content.
pub(crate) async fn preview_checkout_legacy_permissions(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(query): Query<LegacyPermissionQuery>,
) -> Result<Json<LegacyPermissionPreview>, ApiError> {
    let LegacyPermissionSource {
        checkout,
        vault: source,
        locator: legacy_project,
    } = legacy_permission_source(&state, &reference, &query.source)?;
    let count = tokio::task::spawn_blocking(move || {
        hotsheet_aitools::count_legacy_permission_rules(&source, &legacy_project)
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
    .map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "legacy permission vault unavailable",
        )
    })?;
    Ok(Json(LegacyPermissionPreview {
        checkout: checkout.permission_identity(),
        project_name: checkout.alias,
        source: query.source,
        count,
    }))
}

/// Delete old source-scoped answers after explicit confirmation. Withdraw active cached
/// grants before touching storage, so a failed write stays fail closed (HS2-AFSF4X).
pub(crate) async fn discard_checkout_legacy_permissions(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(body): Json<LegacyPermissionDiscardRequest>,
) -> Result<Json<LegacyPermissionDiscardOutcome>, ApiError> {
    if !body.confirm {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "explicit legacy-answer deletion confirmation required",
        ));
    }
    if state.permission_rules_loading.load(Ordering::Acquire) {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "permission rules still loading",
        ));
    }
    let LegacyPermissionSource {
        checkout,
        vault: source,
        locator: legacy_project,
    } = legacy_permission_source(&state, &reference, &body.source)?;
    let state_for_peers = state.clone();
    let checkout_id = checkout.id.to_string();
    let source_id = body.source.clone();
    tokio::task::spawn_blocking(move || {
        invalidate_peer_legacy_permissions(&state_for_peers, &checkout_id, &source_id)
    })
    .await
    .map_err(|_| peer_discard_unavailable())??;
    let aliases = state
        .permission_rule_paths
        .lock_or_recover()
        .iter()
        .filter(|(project, path)| {
            !project.starts_with("checkout:") && crate::watcher::same_path(path, &source)
        })
        .map(|(project, _)| project.clone())
        .collect::<Vec<_>>();
    for alias in &aliases {
        state.permissions.drop_durable_rules_for_project(alias);
        emit_permission_rules_changed(&state, alias);
    }
    let source_for_write = source.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        hotsheet_aitools::discard_legacy_permission_rules(&source_for_write, &legacy_project)
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
    .map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "legacy permission vault unavailable",
        )
    })?;
    let (key, rules) =
        hotsheet_aitools::load_existing_permission_rules_with_key(&source).map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "legacy answers deleted but cache reload failed",
            )
        })?;
    for alias in aliases {
        let restored = rules
            .iter()
            .filter(|rule| alias.is_empty() || rule.project == alias)
            .cloned()
            .map(|mut rule| {
                rule.project = alias.clone();
                rule
            })
            .collect();
        state
            .permissions
            .add_project_rules(alias.clone(), key, restored);
        emit_permission_rules_changed(&state, &alias);
    }
    Ok(Json(LegacyPermissionDiscardOutcome { discarded: outcome }))
}

// ---- permission round-trip (HS2-9R9YZW) ------------------------------------------

/// `GET /permissions` — the requests a driven tool is currently blocked on, for a client
/// to render + answer. Each carries the raising connection + the `(tool, action)` asked.
pub(crate) async fn list_permissions(State(state): State<AppState>) -> Json<Vec<PermissionInfo>> {
    // HS2-XHQ1EH: show orchestrator requests filed headlessly or before this server
    // started, and settle ones answered elsewhere.
    crate::routes::orchestration_permissions::sync_waiting(&state).await;
    let rule_projects = state.permission_rule_paths.lock_or_recover().clone();
    Json(
        state
            .permissions
            .pending()
            .into_iter()
            .map(|request| {
                let suggestions =
                    hotsheet_aitools::suggest_secret_spans(&request.tool, &request.action);
                if let Some(setup_refresh) = request.setup_refresh {
                    // HS2-K99RB5: a person allows or denies a project-open refresh once.
                    return PermissionInfo {
                        id: request.id,
                        project: request.project,
                        connection: request.connection,
                        tool: request.tool,
                        action: request.action,
                        agent: request.agent,
                        always_allow_supported: false,
                        suggestions: Vec::new(),
                        requester: Some("setup_refresh"),
                        orchestrator: None,
                        setup_refresh: Some(setup_refresh),
                    };
                }
                if let Some(orchestrator) = request.orchestrator {
                    // HS2-XHQ1EH: the orchestration runtime remembers its own rules;
                    // a request asked each time offers no Always Allow.
                    return PermissionInfo {
                        id: request.id,
                        project: request.project,
                        connection: request.connection,
                        tool: request.tool,
                        action: request.action,
                        agent: request.agent,
                        always_allow_supported: !orchestrator.each_time,
                        suggestions: Vec::new(),
                        requester: Some("orchestrator"),
                        orchestrator: Some(orchestrator),
                        setup_refresh: None,
                    };
                }
                PermissionInfo {
                    id: request.id,
                    project: request.project.clone(),
                    connection: request.connection,
                    tool: request.tool,
                    action: request.action,
                    agent: request.agent,
                    requester: None,
                    orchestrator: None,
                    setup_refresh: None,
                    always_allow_supported: !state
                        .permission_rules_loading
                        .load(std::sync::atomic::Ordering::Acquire)
                        && rule_projects.get(&request.project).is_some_and(|path| {
                            if path.is_file() {
                                hotsheet_aitools::permission_rules_health(path).is_ok()
                            } else {
                                !path.exists()
                                    && !request.project.starts_with("checkout:")
                                    && !state.permissions.durable_rules_locked()
                                    && !state.permissions.rules().iter().any(|rule| {
                                        rule.scope == hotsheet_aitools::PermissionScope::Always
                                            && rule.project == request.project
                                    })
                            }
                        }),
                    suggestions,
                }
            })
            .collect(),
    )
}

/// Client-facing pending permission request. The capability flag is explicit so a client
/// never offers a durable response when this server has no rule store configured.
#[derive(Serialize)]
pub(crate) struct PermissionInfo {
    id: u64,
    project: String,
    connection: String,
    tool: String,
    action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    always_allow_supported: bool,
    suggestions: Vec<hotsheet_aitools::PermissionSecretSuggestion>,
    /// HS2-XHQ1EH: `orchestrator` for an orchestration project's request, HS2-K99RB5:
    /// `setup_refresh` for an "ask first" project-open refresh; absent for an AI tool's.
    #[serde(skip_serializing_if = "Option::is_none")]
    requester: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    orchestrator: Option<hotsheet_aitools::OrchestratorAsk>,
    /// HS2-K99RB5: what a `setup_refresh` request would change.
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_refresh: Option<hotsheet_aitools::SetupRefreshAsk>,
}

/// Body for `POST /permissions/ask`: who's asking + what.
#[derive(Deserialize)]
pub(crate) struct AskBody {
    #[serde(default)]
    project: String,
    /// The live connection id (so a client attributes the prompt to the right tool).
    connection: String,
    /// The tool/action asking (e.g. `"Bash"`, `"Edit"`) — the rule-match key.
    tool: String,
    action: String,
    #[serde(default)]
    agent: Option<String>,
    /// A trusted interactive hook's hosting terminal. Presence proves its permission bridge is
    /// live even if its earlier SessionStart event never reached the server (HS2-XYSXVT).
    #[serde(default)]
    terminal_id: Option<String>,
    /// Identifies the reporting session so a late end from an earlier session cannot clear it.
    #[serde(default)]
    session_id: Option<String>,
    /// The asking session's working directory, from the hook input. A hook under a shared host
    /// (the Codex app-server daemon) cannot trust its inherited project, so it sends none and the
    /// project is the registered checkout containing this directory (HS2-HSFVHC).
    #[serde(default)]
    cwd: Option<String>,
}

/// The project an ask belongs to: the hook's own, else the registered checkout containing its
/// working directory (HS2-HSFVHC), else this server's primary store.
fn ask_project(state: &AppState, project: String, cwd: Option<&str>) -> String {
    if !project.is_empty() {
        return project;
    }
    cwd.filter(|cwd| !cwd.trim().is_empty())
        .and_then(|cwd| {
            crate::routes::terminals::usage_store::checkout_containing(
                state,
                std::path::Path::new(cwd),
            )
        })
        .map_or_else(
            || state.store.root().display().to_string(),
            |checkout| format!("checkout:{}", checkout.id),
        )
}

/// A read-only authenticated probe for the exact route and secret a local hook would use.
/// It never announces a session or changes an AI terminal connection state.
pub(crate) async fn probe_permission_bridge(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if state.is_stopping() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "server is stopping",
        ));
    }
    Ok(Json(serde_json::json!({ "bridge_reachable": true })))
}

/// `POST /permissions/ask` `{connection, tool, action}` — raise a permission request and
/// **block** until a human answers over the route-back (`POST /permissions/{id}`), up to a
/// timeout then a safe `deny`. This is the *asking* side, for an external tool transport
/// like the Claude PreToolUse hook (HS2-YMR9HE). An allow-rule answers immediately.
pub(crate) async fn ask_permission(
    State(state): State<AppState>,
    Json(body): Json<AskBody>,
) -> Response {
    if state.is_stopping() {
        return permission_ask_stopping();
    }
    if let Some(terminal_id) = body.terminal_id.as_deref().filter(|id| !id.is_empty()) {
        // The authenticated hook has reached the permission bridge. Publish this before the
        // request parks for a human answer so the tab does not show a stale unplugged icon.
        // A terminal that ended meanwhile is ignored; it must not be resurrected.
        let _ = connect_terminal_ai(
            State(state.clone()),
            Path(terminal_id.to_owned()),
            Json(TerminalAiConnectionReq {
                agent: body.agent.clone(),
                checkout_id: None,
                session_id: body.session_id.clone(),
                codex_home: None,
                source: TerminalHookSource::PermissionRequest,
                messaging_socket: None,
                messaging_token: None,
                tool_version: None,
            }),
        )
        .await;
    }
    let project = ask_project(&state, body.project, body.cwd.as_deref());
    if project.starts_with("checkout:") {
        state.register_checkout_permission_rules(&project);
    }
    let bridge = state.permissions.clone();
    // The wait is async (HS2-43YT58): a pending ask parks no thread, so hundreds of open
    // hooks cannot exhaust the blocking pool shared with offloaded API requests. A hook that
    // disconnects drops this future, which withdraws its pending prompt as a one-time deny
    // instead of leaving it visible until the 24-hour safety timeout.
    let ask = bridge.request_timeout_with_pending_async(
        hotsheet_aitools::PermissionAsk {
            project,
            connection: body.connection,
            tool: body.tool,
            action: body.action,
            agent: body.agent,
        },
        hotsheet_aitools::DEFAULT_PERMISSION_TIMEOUT,
        hotsheet_aitools::PermissionDecision::Deny,
        |_| {},
        |_| {},
    );
    // A stopping server must not hold the hook open (HS2-W1KJR4): answer 503 so the hook
    // falls back to the tool's native prompt. Dropping the ask withdraws the pending prompt.
    let decision = tokio::select! {
        decision = ask => decision,
        () = state.stopping() => return permission_ask_stopping(),
    };
    let allow = decision == hotsheet_aitools::PermissionDecision::Allow;
    Json(serde_json::json!({ "decision": if allow { "allow" } else { "deny" } })).into_response()
}

/// `503` for a permission ask on a stopping server: the hook treats it as a transport
/// failure and falls back to the tool's native prompt (HS2-W1KJR4).
fn permission_ask_stopping() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({ "error": "server is shutting down" })),
    )
        .into_response()
}

/// One driven connection as reported by `GET /connections`.
#[derive(Serialize)]
pub(crate) struct ConnectionInfo {
    id: String,
    tool: String,
    project: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    /// `main` | `worker`.
    role: String,
    /// Whether the connection is busy (a turn is actively streaming) right now.
    busy: bool,
    /// Available semantic actions. Capability is represented by presence, never an inert
    /// `can_interrupt` boolean.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    actions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    permission_mode: Option<String>,
    /// A busy client drive's running turn and its timing (HS2-14X4AF, HS2-XV1VCR).
    #[serde(skip_serializing_if = "Option::is_none")]
    turn_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    turn_started_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_event_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    in_flight_tool: Option<client_drive::InFlightTool>,
}

/// `GET /connections` — what the server's driving loop is currently running (HS2-TCV3BF):
/// one entry per in-flight driven ticket. Empty when nothing is being driven.
pub(crate) async fn list_connections(State(state): State<AppState>) -> Json<Vec<ConnectionInfo>> {
    let now = now_ms();
    let reg = state.drive_registry.lock_or_recover();
    let infos = reg
        .list()
        .into_iter()
        .map(|c| {
            // A live terminal session with a session-push adapter accepts messages
            // (HS2-PEJ962); its tool-native session id is reported once known.
            let push = crate::routes::session_messages::adapter(&state, &c.id);
            (c, push)
        })
        .map(|(c, push)| ConnectionInfo {
            id: c.id.clone(),
            tool: c.tool.clone(),
            project: c.project.clone(),
            source: None,
            role: format!("{:?}", c.role).to_lowercase(),
            busy: reg.is_busy(&c.id, now),
            actions: push
                .as_ref()
                .map(|_| vec![crate::routes::session_messages::MESSAGE_ACTION.to_string()])
                .unwrap_or_default(),
            session_id: push.as_ref().and_then(|push| push.session_id()),
            last_error: None,
            model: None,
            effort: None,
            permission_mode: None,
            turn_id: None,
            turn_started_at_ms: None,
            last_event_at_ms: None,
            in_flight_tool: None,
        })
        .collect::<Vec<_>>();
    drop(reg);
    let mut infos = infos;
    for client in state.client_drives.list() {
        if infos.iter().any(|existing| existing.id == client.id) {
            continue;
        }
        infos.push(ConnectionInfo {
            id: client.id,
            tool: client.tool,
            project: client.project,
            source: Some(client.source),
            role: client.role,
            busy: client.busy,
            actions: client.actions,
            session_id: client.session_id,
            last_error: client.last_error,
            model: client.model,
            effort: client.effort,
            permission_mode: client.permission_mode,
            turn_id: client.turn_id,
            turn_started_at_ms: client.turn_started_at_ms,
            last_event_at_ms: client.last_event_at_ms,
            in_flight_tool: client.in_flight_tool,
        });
    }
    infos.sort_by(|left, right| left.id.cmp(&right.id));
    Json(infos)
}

#[derive(Deserialize, Clone)]
pub(crate) struct CreateDriveConnectionReq {
    tool: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    /// The chat's permission mode (HS2-NHRDMW); omitted = the project's saved default for
    /// this tool, else the plugin default.
    #[serde(default)]
    permission_mode: Option<String>,
    #[serde(default)]
    checkout: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    connection_id: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
}

pub(crate) fn discovered_ai_tools(
    state: &AppState,
    refresh: bool,
) -> Vec<hotsheet_plugins::AiToolDescriptor> {
    discover_ai_tools_memoized(
        &state.model_catalogs,
        &state.ai_tool_generation,
        &state.ai_tool_discovery,
        &state.plugin_dirs,
        refresh,
        std::time::Instant::now(),
    )
}

/// Blocking AI-tool discovery through the short-lived memo (HS2-QV8B7R). The generation is
/// read under the catalog lock, so callers that queued behind a scan reuse its result
/// unless an invalidation landed after it started.
/// `arrived` is when the caller asked, read before it queues on the lock, so a caller that
/// waited behind a running scan is answered by it rather than rescanning (HS2-XZ3TTH).
fn discover_ai_tools_memoized(
    catalogs: &Mutex<ai_tool_discovery::AiToolDiscoveryCache>,
    generation: &AtomicU64,
    config: &ai_tool_discovery::AiToolDiscoveryConfig,
    plugin_dirs: &[std::path::PathBuf],
    refresh: bool,
    arrived: std::time::Instant,
) -> Vec<hotsheet_plugins::AiToolDescriptor> {
    let mut cache = catalogs.lock_or_recover();
    let generation = generation.load(Ordering::Acquire);
    cache.discover(
        arrived,
        generation,
        config.ttl,
        refresh,
        |catalogs, refresh| (config.scanner)(plugin_dirs, catalogs, refresh),
        std::time::Instant::now,
    )
}

impl AppState {
    /// Drop the memoized AI-tool discovery after tool installation or plugin state changed,
    /// without waiting for a discovery in progress (HS2-QV8B7R).
    pub(crate) fn invalidate_ai_tool_discovery(&self) {
        self.ai_tool_generation.fetch_add(1, Ordering::AcqRel);
        // HS2-0VTQFF: capacity's model reading comes from the same discovery.
        self.capacity.forget_models();
    }
}

/// Discover AI tools **off the async runtime**.
///
/// AI-tool discovery launches blocking `--version`/`models` subprocesses for every
/// installed drivable tool (even a warm cache re-checks each tool's runtime version),
/// and it takes the single shared `model_catalogs` mutex for the whole scan. Running it
/// inline in an async handler both starves a tokio worker for the duration and serializes
/// unrelated concurrent requests behind it — the mechanism behind a second web client
/// loading far slower than the first (HS2-10R4VV). Move the whole scan (and its lock) to
/// the blocking pool so the async workers stay free. See HS2-S66BZZ.
///
/// The result is memoized for the configured TTL (default
/// [`ai_tool_discovery::AI_TOOL_DISCOVERY_TTL`]) under the same
/// lock, so project activation's `/ai-tools` and `/ai-settings` share one scan and
/// concurrent callers coalesce onto it; `refresh` bypasses and repopulates the memo
/// (HS2-QV8B7R).
pub(crate) async fn discovered_ai_tools_off_runtime(
    state: &AppState,
    refresh: bool,
) -> Vec<hotsheet_plugins::AiToolDescriptor> {
    let catalogs = state.model_catalogs.clone();
    let generation = state.ai_tool_generation.clone();
    let config = state.ai_tool_discovery.clone();
    let plugin_dirs = state.plugin_dirs.clone();
    let arrived = std::time::Instant::now();
    // A detached thread, not the blocking pool (HS2-NPBZJ9): the scan runs installed tools'
    // `--version`/catalog subprocesses with no deadline of their own, and the runtime waits
    // for every `spawn_blocking` task when it drops. A probe that hangs past a stop (or past
    // its abandoned request) must not hold the process; its result is only a cache fill.
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("ai-tool-discovery".into())
        .spawn(move || {
            let _ = sender.send(discover_ai_tools_memoized(
                &catalogs,
                &generation,
                &config,
                &plugin_dirs,
                refresh,
                arrived,
            ));
        });
    if spawned.is_err() {
        return Vec::new();
    }
    receiver.await.unwrap_or_default()
}

#[derive(Default, Deserialize)]
pub(crate) struct AiToolsQuery {
    #[serde(default)]
    refresh: bool,
}

pub(crate) async fn list_ai_tools(
    State(state): State<AppState>,
    Query(query): Query<AiToolsQuery>,
) -> Json<Vec<hotsheet_plugins::AiToolDescriptor>> {
    Json(discovered_ai_tools_off_runtime(&state, query.refresh).await)
}

/// `GET /plugins/status` (HS2-YJCPD5): plugin directories in the server's search path
/// that discovery skipped, each with its load error (for example an id or write target
/// refused by HS2-80JHZD), so a third-party plugin never drops out silently.
#[derive(Serialize)]
pub(crate) struct PluginStatus {
    skipped: Vec<hotsheet_plugins::SkippedPlugin>,
}

pub(crate) async fn get_plugin_status(
    State(state): State<AppState>,
) -> Result<Json<PluginStatus>, ApiError> {
    let plugin_dirs = state.plugin_dirs.clone();
    let skipped =
        tokio::task::spawn_blocking(move || hotsheet_plugins::skipped_plugins(&plugin_dirs))
            .await
            .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    Ok(Json(PluginStatus { skipped }))
}

/// The settings key holding the default Drive tool, model, and effort.
const AI_DEFAULTS_SETTING: &str = "ai.defaults";

/// A saved AI default from one settings scope, kept only while it still names an installed tool.
fn saved_ai_defaults(
    settings: &Settings,
    scope: hotsheet_ticketing::Scope,
    tools: &[hotsheet_plugins::AiToolDescriptor],
) -> Result<Option<hotsheet_plugins::AiToolDefaults>, ApiError> {
    Ok(stored_ai_defaults(settings, scope)?
        .map(|defaults| hotsheet_plugins::sanitize_ai_defaults(tools, defaults))
        .filter(|defaults| hotsheet_plugins::validate_ai_defaults(tools, defaults).is_ok()))
}

/// The AI defaults stored in one scope, unvalidated.
fn stored_ai_defaults(
    settings: &Settings,
    scope: hotsheet_ticketing::Scope,
) -> Result<Option<hotsheet_plugins::AiToolDefaults>, ApiError> {
    Ok(settings
        .get(AI_DEFAULTS_SETTING, scope)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?
        .and_then(hotsheet_plugins::ai_defaults_from_storage))
}

/// Keep configured order available to command delivery even if discovery promoted a backup.
pub(super) fn configured_ai_defaults(
    state: &AppState,
    project: &Settings,
) -> Result<Option<hotsheet_plugins::AiToolDefaults>, ApiError> {
    match stored_ai_defaults(project, hotsheet_ticketing::Scope::Local)? {
        Some(defaults) => Ok(Some(defaults)),
        None => stored_ai_defaults(
            &Settings::with_global_home(state.store.root(), state.machine_home()),
            hotsheet_ticketing::Scope::Global,
        ),
    }
}

/// The permission mode saved for `tool` in one settings scope (HS2-NHRDMW): its provider entry,
/// else the top-level value when it is the default provider.
fn saved_permission_mode(
    settings: &Settings,
    scope: hotsheet_ticketing::Scope,
    tool: &str,
) -> Option<String> {
    let defaults = stored_ai_defaults(settings, scope).ok().flatten()?;
    defaults
        .providers
        .get(tool)
        .and_then(|entry| entry.permission_mode.clone())
        .or_else(|| {
            (defaults.tool == tool)
                .then_some(defaults.permission_mode)
                .flatten()
        })
}

/// The launch permission mode for a new drive (HS2-NHRDMW): the requested mode (validated when
/// the tool is discovered), else the mode the resumed chat last used (HS2-Z5QVXW), else the
/// project's saved default for the tool, else the machine-wide one, else `None` (the plugin's
/// declared default applies at launch). A remembered or saved mode the installed tool no longer
/// declares is skipped rather than failing the launch.
async fn launch_permission_mode(
    state: &AppState,
    tool: &str,
    requested: Option<String>,
    resumed: Option<String>,
    project: Option<&Settings>,
) -> Result<Option<String>, ApiError> {
    let tools = discovered_ai_tools_off_runtime(state, false).await;
    let descriptor = tools.iter().find(|candidate| candidate.id == tool);
    if let Some(mode) = requested {
        if let Some(descriptor) = descriptor {
            hotsheet_plugins::validate_permission_mode(descriptor, &mode)
                .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?;
        }
        return Ok(Some(mode));
    }
    if let Some(mode) = resumed.filter(|mode| {
        descriptor.is_none_or(|descriptor| {
            hotsheet_plugins::validate_permission_mode(descriptor, mode).is_ok()
        })
    }) {
        return Ok(Some(mode));
    }
    let saved = project
        .and_then(|settings| {
            saved_permission_mode(settings, hotsheet_ticketing::Scope::Local, tool)
        })
        .or_else(|| {
            saved_permission_mode(
                &Settings::with_global_home(state.store.root(), state.machine_home()),
                hotsheet_ticketing::Scope::Global,
                tool,
            )
        });
    // A saved mode the installed tool no longer declares falls back to the plugin default.
    Ok(match descriptor {
        Some(descriptor) => saved
            .filter(|mode| hotsheet_plugins::validate_permission_mode(descriptor, mode).is_ok()),
        None => None,
    })
}

/// The effective AI defaults: the project's own choice (machine-local project settings, HS2-SW5S13),
/// else the legacy machine-wide value, else the discovered default tool.
pub(crate) async fn effective_ai_settings(
    state: &AppState,
    project: Option<&Settings>,
) -> Result<hotsheet_plugins::AiToolDefaults, ApiError> {
    let tools = discovered_ai_tools_off_runtime(state, false).await;
    let project_defaults = match project {
        Some(settings) => saved_ai_defaults(settings, hotsheet_ticketing::Scope::Local, &tools)?,
        None => None,
    };
    let saved = match project_defaults {
        Some(defaults) => Some(defaults),
        None => saved_ai_defaults(
            &Settings::with_global_home(state.store.root(), state.machine_home()),
            hotsheet_ticketing::Scope::Global,
            &tools,
        )?,
    };
    saved
        .or_else(|| hotsheet_plugins::default_ai_settings(&tools))
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no drivable AI tools are installed"))
}

/// Validate and store AI defaults in one settings scope, keeping the per-provider choices for
/// tools that are not installed right now (HS2-EK24KF). Returns the value as served back.
async fn save_ai_settings(
    state: &AppState,
    settings: &Settings,
    scope: hotsheet_ticketing::Scope,
    defaults: &hotsheet_plugins::AiToolDefaults,
) -> Result<hotsheet_plugins::AiToolDefaults, ApiError> {
    let tools = discovered_ai_tools_off_runtime(state, false).await;
    let previous = stored_ai_defaults(settings, scope)?;
    let prepared =
        hotsheet_plugins::prepare_ai_defaults_for_save(&tools, defaults, previous.as_ref())
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?;
    settings
        .set(
            AI_DEFAULTS_SETTING,
            hotsheet_plugins::ai_defaults_for_storage(&prepared),
            scope,
        )
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(hotsheet_plugins::sanitize_ai_defaults(&tools, prepared))
}

#[derive(Serialize)]
pub(crate) struct CheckoutAiSettingsView {
    #[serde(flatten)]
    defaults: hotsheet_plugins::AiToolDefaults,
    /// Supplied only when the effective provider sequence differs from the saved choices.
    #[serde(skip_serializing_if = "Option::is_none")]
    configured_tool_order: Option<Vec<String>>,
}

/// A project's AI defaults (HS2-SW5S13): stored in the checkout's machine-local settings because the
/// installed tools and models differ per machine; a project without a choice inherits the
/// machine-wide value.
pub(crate) async fn get_checkout_ai_settings(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<CheckoutAiSettingsView>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let defaults = effective_ai_settings(&state, Some(&settings)).await?;
    let configured_tool_order = configured_ai_defaults(&state, &settings)?
        .filter(|configured| configured.ordered_tools().ne(defaults.ordered_tools()))
        .map(|configured| configured.ordered_tools().map(str::to_owned).collect());
    Ok(Json(CheckoutAiSettingsView {
        defaults,
        configured_tool_order,
    }))
}

pub(crate) async fn put_checkout_ai_settings(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(defaults): Json<hotsheet_plugins::AiToolDefaults>,
) -> Result<Json<hotsheet_plugins::AiToolDefaults>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    Ok(Json(
        save_ai_settings(
            &state,
            &settings,
            hotsheet_ticketing::Scope::Local,
            &defaults,
        )
        .await?,
    ))
}

/// The machine-wide AI defaults: the fallback for projects without their own choice.
pub(crate) async fn get_ai_settings(
    State(state): State<AppState>,
) -> Result<Json<hotsheet_plugins::AiToolDefaults>, ApiError> {
    Ok(Json(effective_ai_settings(&state, None).await?))
}

pub(crate) async fn put_ai_settings(
    State(state): State<AppState>,
    Json(defaults): Json<hotsheet_plugins::AiToolDefaults>,
) -> Result<Json<hotsheet_plugins::AiToolDefaults>, ApiError> {
    Ok(Json(
        save_ai_settings(
            &state,
            &Settings::with_global_home(state.store.root(), state.machine_home()),
            hotsheet_ticketing::Scope::Global,
            &defaults,
        )
        .await?,
    ))
}

/// A created chat connection; a default launch (HS2-1D2JED) also says how its provider was chosen.
#[derive(Serialize)]
pub(crate) struct CreatedDriveConnection {
    #[serde(flatten)]
    info: client_drive::ClientConnectionInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    launch: Option<launch_provider_order::LaunchOutcome>,
}

pub(crate) async fn create_drive_connection(
    State(state): State<AppState>,
    Json(request): Json<CreateDriveConnectionReq>,
) -> Result<(StatusCode, Json<CreatedDriveConnection>), ApiError> {
    if request.tool.trim() == launch_provider_order::DEFAULT_LAUNCH_TOOL {
        let (info, launch) = create_default_drive_connection(state, request).await?;
        return Ok((
            StatusCode::CREATED,
            Json(CreatedDriveConnection {
                info,
                launch: Some(launch),
            }),
        ));
    }
    let (info, _) = create_drive_connection_inner(state, request).await?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedDriveConnection { info, launch: None }),
    ))
}

/// HS2-1D2JED: start a new chat on the first available provider in the saved order, each with
/// its own saved settings, moving on when one cannot be prepared. A named tool never gets here.
async fn create_default_drive_connection(
    state: AppState,
    request: CreateDriveConnectionReq,
) -> Result<
    (
        client_drive::ClientConnectionInfo,
        launch_provider_order::LaunchOutcome,
    ),
    ApiError,
> {
    // A client-chosen `connection_id` names a new chat (every drawer chat sends one); only a
    // `session_id` resumes, and a resumed session belongs to its own tool (HS2-QDNN1T).
    if request.session_id.is_some() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "resuming a session needs its own tool, not the default",
        ));
    }
    let settings = match request.checkout.as_deref() {
        Some(reference) => checkout_settings(&state, reference)?.1,
        None => Settings::with_global_home(state.store.root(), state.machine_home()),
    };
    let order = launch_provider_order::launch_plan(&state, &settings)
        .await?
        .ok_or_else(|| {
            ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "no AI tool is installed")
                .with_code(DRIVE_CANDIDATE_UNAVAILABLE)
        })?;
    launch_provider_order::launch_first(order, |candidate| {
        let attempt = CreateDriveConnectionReq {
            tool: candidate.tool,
            model: candidate.model,
            effort: candidate.effort,
            permission_mode: candidate.permission_mode,
            ..request.clone()
        };
        let state = state.clone();
        async move {
            create_drive_connection_inner(state, attempt)
                .await
                .map(|(info, _)| info)
        }
    })
    .await
}

async fn create_drive_connection_inner(
    state: AppState,
    request: CreateDriveConnectionReq,
) -> Result<(client_drive::ClientConnectionInfo, bool), ApiError> {
    if request.tool.trim().is_empty() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "tool is required"));
    }
    if request.model.is_some() || request.effort.is_some() {
        let tools = discovered_ai_tools_off_runtime(&state, false).await;
        if tools.iter().any(|tool| tool.id == request.tool) {
            hotsheet_plugins::validate_ai_defaults(
                &tools,
                &hotsheet_plugins::AiToolDefaults {
                    tool: request.tool.clone(),
                    model: request.model.clone(),
                    effort: request.effort.clone(),
                    ..Default::default()
                },
            )
            .map_err(|error| {
                ApiError::new(StatusCode::BAD_REQUEST, error).with_code(DRIVE_CANDIDATE_UNAVAILABLE)
            })?;
        }
    }
    let mut project_settings = None;
    let mut permission_identity = format!("unregistered:{}", state.store.root().display());
    let (project_path, source_id, drive_store) =
        if let Some(reference) = request.checkout.as_deref() {
            let checkout = state
                .checkout_registry
                .resolve(reference)
                .map_err(|error| {
                    let status = match error {
                        hotsheet_ticketing::checkouts::CheckoutError::NotFound(_) => {
                            StatusCode::NOT_FOUND
                        }
                        hotsheet_ticketing::checkouts::CheckoutError::Ambiguous(_) => {
                            StatusCode::CONFLICT
                        }
                        _ => StatusCode::BAD_REQUEST,
                    };
                    ApiError::new(status, error.to_string())
                })?;
            let project_path = std::path::PathBuf::from(&checkout.root);
            permission_identity = checkout.permission_identity();
            state.register_checkout_permission_rules(&permission_identity);
            project_settings = Some(checkout.settings());
            let source = checkout_source_for_create(&state, reference, request.source.as_deref())?;
            if source.is_external_provider() {
                return Err(ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!(
                        "ticket source '{}' does not support local client-drive activity",
                        source.connection_id
                    ),
                ));
            }
            let entry = state.host.get(&source.connection_id).ok_or_else(|| {
                ApiError::new(
                    StatusCode::CONFLICT,
                    format!(
                        "ticket source '{}' is not hosted by this server",
                        source.connection_id
                    ),
                )
            })?;
            (project_path, source.connection_id, entry.store)
        } else {
            (
                state.store.root().to_path_buf(),
                multistore::store_url_id(&state.store),
                state.store.clone(),
            )
        };
    let resumed_mode = request.session_id.as_deref().and_then(|session_id| {
        state.client_drives.session_permission_mode(
            &project_path.display().to_string(),
            &request.tool,
            session_id,
        )
    });
    let permission_mode = launch_permission_mode(
        &state,
        &request.tool,
        request.permission_mode,
        resumed_mode,
        project_settings.as_ref(),
    )
    .await?;
    let mut env = vec![
        format!("HOTSHEET_PROJECT={}", project_path.display()),
        format!("HOTSHEET_PERMISSION_PROJECT={permission_identity}"),
    ];
    if let Some(url) = state.terminal_server_url.with_lock(|value| value.clone()) {
        env.push(format!("HOTSHEET_SERVER={url}"));
        env.push(format!("HOTSHEET_SECRET={}", state.secret.expose()));
    }
    tokio::select! {
        biased;
        () = state.stopping() => {
            return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "server is stopping"));
        }
        () = state.client_drives.wait_for_orphaned_drive(&request.tool, request.connection_id.as_deref()) => {}
    }
    let (info, created) = state
        .client_drives
        .create_or_attach_with_disposition(
            client_drive::PrepareDrive {
                journal_home: Some(state.machine_home().to_path_buf()),
                store_path: drive_store.root().to_path_buf(),
                source_id,
                project_path,
                tool: request.tool,
                env,
                permission_bridge: state.permission_bridge(),
                persistent_home: None,
                model: request.model,
                effort: request.effort,
                permission_mode,
                ai_drive: state.ai_drive_route(),
            },
            request.connection_id,
            request.session_id,
        )
        .map_err(client_drive_api_error)?;
    state.emit_drive_updated(&info);
    Ok((info, created))
}

pub(crate) async fn delete_drive_connection(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|error| {
            let status = match error {
                hotsheet_ticketing::checkouts::CheckoutError::NotFound(_) => StatusCode::NOT_FOUND,
                hotsheet_ticketing::checkouts::CheckoutError::Ambiguous(_) => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            ApiError::new(status, error.to_string())
        })?;
    let project = std::path::PathBuf::from(checkout.root)
        .display()
        .to_string();
    let closed = state
        .client_drives
        .close(&project, &id)
        .map_err(client_drive_api_error)?;
    // An idle drive's session ends now; a busy one's when its interrupted turn finishes.
    if let client_drive::DriveClosed::Ended { worker_id } = &closed {
        release_session_claims(state.host.clone(), worker_id.clone()).await;
    }
    if closed != client_drive::DriveClosed::NotFound {
        forget_drive_connection(&state, &project, &id);
    }
    Ok(StatusCode::NO_CONTENT)
}

fn forget_drive_connection(state: &AppState, project: &str, id: &str) {
    state.drive_provider_usage.forget(id);
    let permissions = state.permission_bridge();
    // The chat is gone, so are its "Allow for this chat" answers (HS2-JNHAYB).
    if permissions.forget_connection(id) > 0 {
        emit_permission_rules_changed(state, project);
    }
    for request in permissions
        .pending()
        .into_iter()
        .filter(|request| request.project == project && request.connection == id)
    {
        permissions.resolve(
            request.id,
            hotsheet_aitools::PermissionDecision::Deny,
            hotsheet_aitools::PermissionScope::Once,
        );
    }
}

pub(crate) async fn list_drive_sessions(
    State(state): State<AppState>,
) -> Json<Vec<client_drive::ClientSessionInfo>> {
    Json(
        state
            .client_drives
            .sessions(&state.store.root().display().to_string()),
    )
}

#[derive(Deserialize)]
pub(crate) struct SendDriveTurnReq {
    content: String,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    /// Switch the chat's permission mode from this turn on (HS2-NHRDMW).
    #[serde(default)]
    permission_mode: Option<String>,
    /// Optional client-chosen correlation id for this turn's stream events (HS2-14X4AF).
    #[serde(default)]
    turn_id: Option<String>,
}

/// A scheduled command targets an already claimed ticket and names its session explicitly
/// before the normal client-drive turn is accepted (HS2-MB3BQE).
pub(crate) struct ScheduledDriveTurn {
    /// Only scheduled occurrences retire connections they create; manual/reused sessions stay open.
    pub retire_created: bool,
    pub checkout: String,
    pub project: String,
    pub source: String,
    pub connection_id: String,
    pub session_id: Option<String>,
    pub tool: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    pub content: String,
}

pub(crate) async fn send_scheduled_drive_turn(
    state: &AppState,
    request: ScheduledDriveTurn,
) -> Result<tokio::sync::oneshot::Receiver<DrivenTurnCompletion>, ApiError> {
    let (connection, created) = match state.client_drives.get(&request.connection_id) {
        Ok(connection) => (connection, false),
        Err(client_drive::ClientDriveError::NotFound(_)) => {
            create_drive_connection_inner(
                state.clone(),
                CreateDriveConnectionReq {
                    tool: request.tool.clone(),
                    model: request.model.clone(),
                    effort: request.effort.clone(),
                    permission_mode: request.permission_mode.clone(),
                    checkout: Some(request.checkout),
                    source: Some(request.source.clone()),
                    connection_id: Some(request.connection_id.clone()),
                    session_id: request.session_id,
                },
            )
            .await?
        }
        Err(error) => return Err(client_drive_api_error(error)),
    };
    let retire = created && request.retire_created;
    if connection.tool != request.tool
        || connection.project != request.project
        || connection.source != request.source
        || request
            .model
            .is_some_and(|model| connection.model.as_ref() != Some(&model))
        || request
            .effort
            .is_some_and(|effort| connection.effort.as_ref() != Some(&effort))
        || connection.permission_mode != request.permission_mode
    {
        if retire {
            retire_failed_connection(state, &connection);
        }
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "AI command connection no longer matches the selected provider settings",
        )
        .with_code(DRIVE_CANDIDATE_UNAVAILABLE));
    }
    let (completed, receiver) = tokio::sync::oneshot::channel();
    let sent = send_drive_turn_inner(
        state.clone(),
        request.connection_id.clone(),
        SendDriveTurnReq {
            content: request.content,
            session_id: None,
            model: None,
            effort: None,
            permission_mode: None,
            turn_id: None,
        },
        Some(ScheduledCompletion {
            sender: completed,
            retire,
        }),
    )
    .await
    .map_err(|error| {
        // These responses occur before the provider turn thread is launched.
        if matches!(error.status, StatusCode::CONFLICT | StatusCode::NOT_FOUND) {
            error.with_code(DRIVE_CANDIDATE_UNAVAILABLE)
        } else {
            error
        }
    });
    if sent.is_err() && retire {
        retire_failed_connection(state, &connection);
    }
    let _ = sent?;
    Ok(receiver)
}

fn retire_failed_connection(state: &AppState, connection: &client_drive::ClientConnectionInfo) {
    if matches!(
        state
            .client_drives
            .close_idle(&connection.project, &connection.id),
        Ok(client_drive::DriveClosed::Ended { .. })
    ) {
        forget_drive_connection(state, &connection.project, &connection.id);
        state.emit_drive_updated(connection);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DrivenTurnCompletion {
    Succeeded,
    Failed(Option<hotsheet_ticketing::sync_ai::ProviderLimit>),
    Interrupted,
    Uncertain,
}

fn command_provider_limit(
    structured: Option<hotsheet_ticketing::sync_ai::ProviderLimit>,
    error_type: Option<&str>,
    at: time::OffsetDateTime,
) -> Option<hotsheet_ticketing::sync_ai::ProviderLimit> {
    use hotsheet_ticketing::sync_ai::{ProviderLimit, ProviderLimitKind};
    let mut limit = structured.or_else(|| {
        Some(ProviderLimit {
            kind: ProviderLimitKind::from_error_type(error_type?)?,
            resets_at_ms: None,
            refused_before_execution: false,
        })
    })?;
    limit.resets_at_ms = limit.resets_at_ms.filter(|ms| {
        time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(*ms) * 1_000_000)
            .is_ok_and(|reset| crate::stuck_causes::plausible_reset(reset, at))
    });
    Some(limit)
}

pub(crate) async fn send_drive_turn(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<SendDriveTurnReq>,
) -> Result<(StatusCode, Json<client_drive::ClientConnectionInfo>), ApiError> {
    send_drive_turn_inner(state, id, request, None).await
}

struct ScheduledCompletion {
    sender: tokio::sync::oneshot::Sender<DrivenTurnCompletion>,
    retire: bool,
}

async fn send_drive_turn_inner(
    state: AppState,
    id: String,
    request: SendDriveTurnReq,
    completed: Option<ScheduledCompletion>,
) -> Result<(StatusCode, Json<client_drive::ClientConnectionInfo>), ApiError> {
    if request.content.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "content is required",
        ));
    }
    let connection = state
        .client_drives
        .get(&id)
        .map_err(client_drive_api_error)?;
    if request.model.is_some() || request.effort.is_some() {
        let tools = discovered_ai_tools_off_runtime(&state, false).await;
        if let Some(descriptor) = tools.iter().find(|tool| tool.id == connection.tool) {
            if request.model.is_some()
                && !descriptor
                    .actions
                    .iter()
                    .any(|action| action == "change_model")
            {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "this AI tool cannot change model within a session",
                ));
            }
            if request.effort.is_some()
                && !descriptor
                    .actions
                    .iter()
                    .any(|action| action == "change_effort")
            {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "this AI tool cannot change effort within a session",
                ));
            }
            hotsheet_plugins::validate_ai_defaults(
                &tools,
                &hotsheet_plugins::AiToolDefaults {
                    tool: connection.tool.clone(),
                    model: request.model.clone(),
                    effort: request.effort.clone(),
                    ..Default::default()
                },
            )
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?;
        }
    }
    if let Some(mode) = request.permission_mode
        && connection.permission_mode.as_deref() != Some(mode.as_str())
    {
        let tools = discovered_ai_tools_off_runtime(&state, false).await;
        if let Some(descriptor) = tools.iter().find(|tool| tool.id == connection.tool) {
            if !descriptor
                .actions
                .iter()
                .any(|action| action == "change_permission_mode")
            {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "this AI tool cannot change permission mode within a session",
                ));
            }
            hotsheet_plugins::validate_permission_mode(descriptor, &mode)
                .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?;
        }
        state
            .client_drives
            .set_permission_mode(&id, mode)
            .map_err(client_drive_api_error)?;
    }
    let job = state
        .client_drives
        .begin_correlated_turn(
            &id,
            request.session_id,
            request.model,
            request.effort,
            request.turn_id,
        )
        .map_err(client_drive_api_error)?;
    let info = state
        .client_drives
        .get(&id)
        .map_err(client_drive_api_error)?;
    state.emit_drive_updated(&info);

    let manager = state.client_drives.clone();
    let thread_state = state.clone();
    let thread_store = match FsStore::open(job.store_path()) {
        Ok(store) => store,
        Err(error) => {
            // HS2-N7G94F: no turn thread owns this reservation yet. Undo it before
            // returning so failed-launch cleanup can release the prepared resources.
            let failure = Err(error.to_string());
            let retire = completed
                .as_ref()
                .is_some_and(|completion| completion.retire);
            let ended = if retire {
                manager.finish_transient_turn(&job, &failure)
            } else {
                manager.finish_turn(&job, &failure)
            };
            drop(job);
            if let Some(worker) = ended {
                release_session_claims(state.host.clone(), worker).await;
            }
            if retire {
                forget_drive_connection(&state, &connection.project, &id);
            }
            state.emit_drive_updated(&connection);
            return Err(ApiError::from(error));
        }
    };
    let worker = job.worker_id().to_owned();
    let tool = info.tool.clone();
    let selected_model = job.selected_model().map(str::to_owned);
    let activity_project = info.project.clone();
    let usage_store = info.source.clone();
    let prompt = request.content;
    let thread_id = id.clone();
    let turn_id = job.turn_id().to_owned();
    // HS2-J5AG96: a hosted store answers through its stat-validated claim cache.
    let claim_cache = thread_state
        .host
        .get(&crate::multistore::store_url_id(&thread_store))
        .map(|entry| entry.claims);
    std::thread::spawn(move || {
        let lookup = match &claim_cache {
            Some(cache) => hotsheet_ticketing::metrics::active_ticket_for_workers_cached(
                &thread_store,
                &mut hotsheet_sync::LockExt::lock_or_recover(cache.as_ref()),
                &[&worker],
                &now(),
            ),
            None => hotsheet_ticketing::metrics::active_ticket_for_workers(
                &thread_store,
                &[&worker],
                &now(),
            ),
        };
        let ticket = lookup.unwrap_or_else(|error| {
            tracing::warn!(%error, "looking up client turn ticket failed");
            None
        });
        let mut guard = turn_stream::TurnStreamGuard::default();
        let result = job.run(&prompt, &mut |event| {
            let projected = match event {
                hotsheet_aitools::TurnEvent::Usage(usage) => {
                    let priced = hotsheet_ticketing::metrics::price_event(
                        &thread_store,
                        hotsheet_ticketing::metrics::UsageEvent {
                            ts: now().as_str().to_string(),
                            tool: tool.clone(),
                            model: usage.model.clone().or_else(|| selected_model.clone()),
                            tokens_in: usage.tokens_in,
                            tokens_out: usage.tokens_out,
                            cache_read_tokens: usage.cache_read_in,
                            cost_usd: usage.cost_usd,
                            ticket: ticket.clone(),
                            session: Some(thread_id.clone()),
                        },
                    );
                    if let Err(error) = hotsheet_ticketing::metrics::record(&thread_store, &priced)
                    {
                        tracing::warn!(%error, "recording turn usage metrics failed");
                    } else {
                        // HS2-XFMKHQ: the turn is a usage signal for its tool's capacity;
                        // a client drive has no terminal, so it is unattributed.
                        crate::tool_capacity_signals::usage_appended(
                            &thread_state,
                            None,
                            [&priced],
                        );
                        // The drive's project store gained tokens (HS2-JTTQMY, HS2-B4EQ87).
                        crate::live_state::touch(
                            &thread_state,
                            &crate::multistore::store_url_id(&thread_store),
                        );
                    }
                    // HS2-6ZBZ9V: the session's context stays on its connection's route.
                    if let Some(context) = &usage.context {
                        crate::routes::drive_provider_usage::record_drive_context(
                            &thread_state,
                            &thread_id,
                            &usage_store,
                            context,
                        );
                    }
                    hotsheet_aitools::TurnEvent::Usage(hotsheet_aitools::Usage {
                        model: priced.model,
                        tokens_in: priced.tokens_in,
                        tokens_out: priced.tokens_out,
                        cache_read_in: priced.cache_read_tokens,
                        cost_usd: priced.cost_usd,
                        context: usage.context.clone(),
                    })
                }
                hotsheet_aitools::TurnEvent::NativeActivity { source, payload } => {
                    let id = Ulid::new().to_string();
                    let ts = now().as_str().to_string();
                    let mapped = match source.as_str() {
                        "codex-transcript" => {
                            hotsheet_ticketing::activity::codex_activity(payload, &id, &ts)
                        }
                        "claude-hooks" => {
                            hotsheet_ticketing::activity::claude_activity(payload, &id, &ts)
                        }
                        _ => None,
                    };
                    if let Some(mut activity) = mapped {
                        activity.session = Some(thread_id.clone());
                        activity.project = Some(activity_project.clone());
                        if let Err(error) = thread_state.record_activity(&thread_store, activity) {
                            tracing::warn!(%error, "recording native activity failed");
                        }
                    }
                    event.clone()
                }
                hotsheet_aitools::TurnEvent::Done(reason) => {
                    // HS2-86MK1Y: a typed limit failure is a limit signal for the tool's
                    // capacity; HS2-WTSYQJ: a completed turn of a tool that reports limits
                    // but no usage confirms its recovery. A client drive has no terminal,
                    // so both are unattributed.
                    // HS2-JM0GVB: a usage limit also reads the tool's reset time once.
                    crate::tool_capacity_signals::record_driven_outcome(
                        &thread_state,
                        &tool,
                        reason,
                    );
                    event.clone()
                }
                _ => event.clone(),
            };
            let timing = job.observe_event(&projected);
            for event in guard.observe(&projected) {
                thread_state.emit_timed_turn_event(
                    &thread_store,
                    &thread_id,
                    &turn_id,
                    &tool,
                    event,
                    &timing,
                );
            }
        });
        if let Err(message) = &result {
            for event in guard.transport_failed(message) {
                thread_state.emit_turn_event(
                    &thread_store,
                    &thread_id,
                    None,
                    Some(&turn_id),
                    &tool,
                    event,
                );
            }
        }
        let retiring = completed
            .as_ref()
            .is_some_and(|completion| completion.retire);
        let ended = if retiring {
            manager.finish_transient_turn(&job, &result)
        } else {
            manager.finish_turn(&job, &result)
        };
        if let Some(worker) = ended {
            release_session_claims_blocking(&thread_state.host, &worker);
        }
        if retiring {
            forget_drive_connection(&thread_state, &connection.project, &thread_id);
            // This event is an identity-only invalidation; clients now read the removed drive.
            thread_state.emit_drive_updated(&connection);
        } else if let Ok(info) = manager.get(&thread_id) {
            thread_state.emit_drive_updated(&info);
        }
        // Drop the last launch-resource owner before reporting completion to the schedule.
        drop(job);
        if let Some(completed) = completed {
            use hotsheet_aitools::DoneReason;
            let outcome = match result {
                Ok(done) => match done.reason {
                    DoneReason::Completed => DrivenTurnCompletion::Succeeded,
                    DoneReason::Failed {
                        provider_limit,
                        error_type,
                        ..
                    } => DrivenTurnCompletion::Failed(command_provider_limit(
                        provider_limit,
                        error_type.as_deref(),
                        time::OffsetDateTime::now_utc(),
                    )),
                    DoneReason::Interrupted => DrivenTurnCompletion::Interrupted,
                },
                Err(_) => DrivenTurnCompletion::Uncertain,
            };
            let _ = completed.sender.send(outcome); // the receiver may be gone; nothing to tell
        }
    });
    Ok((StatusCode::ACCEPTED, Json(info)))
}

/// HS2-25TP3N: enter a committed human-feedback reference as the drive's next turn.
pub(crate) async fn send_feedback_turn(
    state: AppState,
    id: String,
    content: String,
) -> Result<(), ApiError> {
    send_drive_turn(
        State(state),
        Path(id),
        Json(SendDriveTurnReq {
            content,
            session_id: None,
            model: None,
            effort: None,
            permission_mode: None,
            turn_id: None,
        }),
    )
    .await
    .map(|_| ())
}

pub(crate) async fn interrupt_drive_turn(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<client_drive::ClientConnectionInfo>), ApiError> {
    state
        .client_drives
        .interrupt(&id)
        .map_err(client_drive_api_error)?;
    let info = state
        .client_drives
        .get(&id)
        .map_err(client_drive_api_error)?;
    state.emit_drive_updated(&info);
    Ok((StatusCode::ACCEPTED, Json(info)))
}

pub(crate) const DRIVE_CANDIDATE_UNAVAILABLE: &str = "drive_candidate_unavailable";
pub(crate) const DRIVE_PREPARE_FAILED: &str = "drive_prepare_failed";

fn client_drive_api_error(error: client_drive::ClientDriveError) -> ApiError {
    use client_drive::ClientDriveError as Error;
    let status = match error {
        Error::NotFound(_) => StatusCode::NOT_FOUND,
        Error::Conflict(_) => StatusCode::CONFLICT,
        Error::Unsupported(_) => StatusCode::METHOD_NOT_ALLOWED,
        Error::Prepare(_) => {
            return ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
                .with_code(DRIVE_PREPARE_FAILED);
        }
        Error::Unavailable | Error::Persistence(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    ApiError::new(status, error.to_string())
}

/// Wall-clock epoch milliseconds (the driving loop's busy-tracking time base).
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
