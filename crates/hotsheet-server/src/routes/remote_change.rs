//! HS2-9DHKTF: remote-change connections and bindings over HTTP (`docs/37` §37.6), through
//! the same workflow as `hotsheet-cli remote-change`
//! (`hotsheet_notify::remote_change::workflow`).
//!
//! The registry is machine-wide, but every route is checkout-scoped: the page that uses them
//! is a project's settings, and the checkout names the sources it may bind (its code checkout
//! and its Git ticket stores). Writes go to the machine registry, which the running hub
//! already watches.
//!
//! The routes sit behind the server's ordinary authentication, like every other settings
//! route. No route returns a credential: a connection's credential reads `stored` or
//! `missing`, the credential write is write-only, and the request body's `Debug` never
//! prints it.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_notify::remote_change::model::RepoIdentity;
use hotsheet_notify::remote_change::workflow::{Workflow, WorkflowError};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

use crate::AppState;
use crate::api_error::ApiError;
use crate::remote_change_runtime::WorkflowParts;
use crate::routes::project_tools::checkout_settings;

#[cfg(test)]
#[path = "remote_change_tests.rs"]
mod tests;

/// `PUT .../connections/{id}`: the same fields as `remote-change connection add`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectionWrite {
    plugin: String,
    #[serde(default)]
    settings: BTreeMap<String, String>,
}

/// `PUT .../connections/{id}/credential`. Write-only; `SecretString` never prints its value.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CredentialWrite {
    value: SecretString,
}

/// `PUT .../bindings`: the same fields as `remote-change bind`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BindingWrite {
    source: String,
    connection: String,
    channel: String,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    repository_id: Option<u64>,
    #[serde(default)]
    refs: Vec<String>,
}

/// `DELETE .../bindings`: a binding's identity.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BindingKey {
    source: String,
    connection: String,
    channel: String,
}

fn error(error: &WorkflowError) -> ApiError {
    let code = error.code();
    let status = match code {
        "not_found" => StatusCode::NOT_FOUND,
        "conflict" | "corrupt" => StatusCode::CONFLICT,
        "invalid" | "unsupported_plugin" => StatusCode::BAD_REQUEST,
        "backend_unreachable" => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    ApiError::new(status, error.to_string()).with_code(code)
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        format!("invalid: {}", message.into()),
    )
    .with_code("invalid")
}

/// A checkout's request: the machine home and the sources the checkout may bind.
struct Target {
    home: std::path::PathBuf,
    parts: WorkflowParts,
    sources: Vec<Value>,
}

impl Target {
    fn new(state: &AppState, reference: &str) -> Result<Self, ApiError> {
        let (checkout, _) = checkout_settings(state, reference)?;
        let home = state.machine_home().to_path_buf();
        Ok(Self {
            parts: state.remote_changes.parts(&home),
            home,
            sources: sources_available(&checkout),
        })
    }

    fn run<T>(
        &self,
        work: impl FnOnce(&Workflow<'_>) -> Result<T, WorkflowError>,
    ) -> Result<T, ApiError> {
        let workflow = Workflow {
            home: &self.home,
            adapters: &self.parts.adapters,
            secrets: self.parts.secrets.as_ref(),
        };
        work(&workflow).map_err(|e| error(&e))
    }

    fn offers(&self, source: &str) -> bool {
        self.sources
            .iter()
            .any(|offered| offered["source"].as_str() == Some(source))
    }
}

/// The sources a checkout may bind: its code checkout, then each linked Git ticket store by
/// its shared identity, which every clone of the store answers to (`docs/37` §37.3). Each
/// names the repository its `origin` remote suggests, and a store its last successful sync.
fn sources_available(checkout: &hotsheet_ticketing::checkouts::Checkout) -> Vec<Value> {
    let mut sources = vec![json!({
        "source": format!("checkout:{}", checkout.id),
        "kind": "code",
        "label": checkout.alias,
        "repository": origin_repository(std::path::Path::new(&checkout.root)),
    })];
    for source in checkout
        .sources
        .iter()
        .filter(|s| s.is_provider(ProviderKind::Git))
    {
        let Some(instance) = checkout.store_instance_ids.get(&source.connection_id) else {
            continue;
        };
        let root = std::path::Path::new(&source.locator);
        let label = root.file_name().map_or_else(
            || source.locator.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
        sources.push(json!({
            "source": format!("store:{instance}"),
            "kind": "store",
            "label": label,
            "connection_id": source.connection_id,
            "repository": origin_repository(root),
            "last_sync_at": hotsheet_ticketing::sync_health::read_record(root)
                .and_then(|record| record.last_success_at),
        }));
    }
    sources
}

/// `owner/name` of a GitHub `origin` remote, as a suggestion for a binding's repository.
fn origin_repository(root: &std::path::Path) -> Option<String> {
    let output = hotsheet_ticketing::git::command_in(root)
        .args(["remote", "get-url", "origin"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    github_full_name(String::from_utf8_lossy(&output.stdout).trim())
}

/// `owner/name` from `git@github.com:owner/name.git`, `ssh://git@github.com/owner/name` or
/// `https://github.com/owner/name(.git)`; `None` for any other host or shape.
pub(crate) fn github_full_name(url: &str) -> Option<String> {
    let path = if let Some(rest) = url.split_once("://").map(|(_, rest)| rest) {
        let (host, path) = rest.split_once('/')?;
        let host = host.rsplit('@').next()?.split(':').next()?;
        host.eq_ignore_ascii_case("github.com").then_some(path)?
    } else {
        let (host, path) = url.split_once(':')?;
        let host = host.rsplit('@').next()?;
        host.eq_ignore_ascii_case("github.com").then_some(path)?
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    (!owner.is_empty() && !name.is_empty() && !name.contains('/'))
        .then(|| format!("{owner}/{name}"))
}

/// Run a request off the async runtime: the workflow reads files and the credential store,
/// and a test calls the event service.
async fn blocking<T: Send + 'static>(
    state: AppState,
    reference: String,
    work: impl FnOnce(&AppState, Target) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(move || {
        let target = Target::new(&state, &reference)?;
        work(&state, target)
    })
    .await
    .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// `GET /checkouts/{reference}/remote-change`: plugins, connections (a credential reads
/// `stored` or `missing`), every binding, this checkout's sources and the latest health.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<Value>, ApiError> {
    blocking(state, reference, |state, target| {
        let mut view = target.run(|workflow| workflow.list())?;
        view["sources_available"] = Value::Array(target.sources.clone());
        view["health"] = serde_json::to_value(state.remote_changes.snapshot())
            .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(view))
    })
    .await
}

/// `PUT .../connections/{id}`: add or change a connection's plugin and settings.
pub(crate) async fn put_connection(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Json(body): Json<ConnectionWrite>,
) -> Result<Json<Value>, ApiError> {
    blocking(state, reference, move |_, target| {
        let (change, next_steps) =
            target.run(|workflow| workflow.add_connection(&id, &body.plugin, body.settings))?;
        Ok(Json(
            json!({ "change": change, "connection": id, "next_steps": next_steps }),
        ))
    })
    .await
}

/// `DELETE .../connections/{id}`: refused while bound; the credential goes with it.
pub(crate) async fn delete_connection(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    blocking(state, reference, move |_, target| {
        let change = target.run(|workflow| workflow.remove_connection(&id))?;
        Ok(Json(json!({ "change": change, "connection": id })))
    })
    .await
}

/// `PUT .../connections/{id}/credential`: store or replace the credential. Never echoed.
pub(crate) async fn put_credential(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Json(body): Json<CredentialWrite>,
) -> Result<Json<Value>, ApiError> {
    blocking(state, reference, move |_, target| {
        let change = target.run(|workflow| workflow.set_secret(&id, Some(body.value.expose())))?;
        Ok(Json(json!({ "change": change, "connection": id })))
    })
    .await
}

/// `DELETE .../connections/{id}/credential`: delete the stored credential.
pub(crate) async fn delete_credential(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    blocking(state, reference, move |_, target| {
        let change = target.run(|workflow| workflow.set_secret(&id, None))?;
        Ok(Json(json!({ "change": change, "connection": id })))
    })
    .await
}

/// `POST .../connections/{id}/test`: one real call through the plugin.
pub(crate) async fn test_connection(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    blocking(state, reference, move |_, target| {
        let report = target.run(|workflow| workflow.test(&id))?;
        serde_json::to_value(report)
            .map(Json)
            .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    })
    .await
}

/// `PUT .../bindings`: bind one of this checkout's sources to a connection's channel.
pub(crate) async fn put_binding(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(body): Json<BindingWrite>,
) -> Result<Json<Value>, ApiError> {
    blocking(state, reference, move |_, target| {
        if !target.offers(&body.source) {
            return Err(invalid(format!(
                "'{}' is not this project's code checkout or one of its Git ticket stores",
                body.source
            )));
        }
        let identity = RepoIdentity {
            id: body.repository_id,
            full_name: body
                .repository
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty()),
        };
        let change = target.run(|workflow| {
            workflow.bind(
                &body.source,
                &body.connection,
                &body.channel,
                identity,
                body.refs,
            )
        })?;
        Ok(Json(json!({
            "change": change,
            "source": body.source,
            "connection": body.connection,
            "channel": body.channel,
        })))
    })
    .await
}

/// `DELETE .../bindings`: remove one binding. Removing one that is not there is `absent`.
pub(crate) async fn delete_binding(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(body): Json<BindingKey>,
) -> Result<Json<Value>, ApiError> {
    blocking(state, reference, move |_, target| {
        let change = target
            .run(|workflow| workflow.unbind(&body.source, &body.connection, &body.channel))?;
        Ok(Json(json!({
            "change": change,
            "source": body.source,
            "connection": body.connection,
            "channel": body.channel,
        })))
    })
    .await
}
