//! HS2-VXGJTD: claim backend configurations and their bindings over HTTP
//! (`docs/36-resource-claims.md` §36.13), through the same workflow as
//! `hotsheet-cli resource backend|namespace|source` (`hotsheet_resource_claims::admin`).
//!
//! Two families share one handler set. `/resource-claim-backends/...` is the machine
//! scope. `/checkouts/{reference}/resource-claim-backends/...` adds the checkout's
//! project registry (`<checkout>/.hotsheet2/resource-claims.json`): reads show both
//! scopes, and writes go to the project unless `?scope=machine` says otherwise.
//!
//! Both sit behind the server's ordinary authentication (Origin, CSRF and paired-session
//! checks, like every other settings route). No route returns key material: views name a
//! credential account, the test reports whether a key is present, and key import is
//! write-only. Key export and secret entry stay on the CLI, and a request never approves
//! an external plugin's code (`PluginTrust::RequireApproved`).

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use hotsheet_resource_claims::admin::{
    AddConfiguration, AdminError, BackendAdmin, PluginTrust, SourceTarget, WriteScope,
    parse_offline,
};
use hotsheet_ticketing::OsKeychain;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::AppState;
use crate::api_error::ApiError;
use crate::routes::project_tools::checkout_settings;

/// `?scope=machine|project` on a checkout route's write; the project by default.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScopeQuery {
    scope: Option<String>,
}

/// `PUT .../configurations/{id}`: the same fields as `resource backend add`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfigurationWrite {
    kind: String,
    #[serde(default)]
    settings: BTreeMap<String, String>,
    #[serde(default)]
    credential: bool,
    #[serde(default)]
    no_key: bool,
    #[serde(default)]
    offline: Option<String>,
}

/// `POST .../configurations/{id}/key`: `generate`, or `import` with the exported key.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeyWrite {
    action: String,
    #[serde(default)]
    key: Option<String>,
}

impl std::fmt::Debug for KeyWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The imported key never reaches a log.
        f.debug_struct("KeyWrite")
            .field("action", &self.action)
            .field("key", &self.key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// `PUT .../namespaces/{namespace}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NamespaceWrite {
    configuration: String,
}

/// `PUT .../sources/{source}`: a configuration, or `like` another bound source.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceWrite {
    #[serde(default)]
    configuration: Option<String>,
    #[serde(default)]
    like: Option<String>,
}

fn error(error: AdminError) -> ApiError {
    let status =
        StatusCode::from_u16(error.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    ApiError::new(status, error.to_string()).with_code(error.code)
}

/// Where a request runs: the machine home, and the checkout root for a checkout route.
struct Target {
    home: PathBuf,
    project: Option<PathBuf>,
    /// The checkout's ticket sources, offered as source-binding choices.
    sources: Vec<Value>,
}

impl Target {
    fn machine(state: &AppState) -> Self {
        Self {
            home: state.machine_home().to_path_buf(),
            project: None,
            sources: Vec::new(),
        }
    }

    fn checkout(state: &AppState, reference: &str) -> Result<Self, ApiError> {
        let (checkout, _) = checkout_settings(state, reference)?;
        // A Git store's shared identity covers every clone, so it is offered first.
        let mut sources = Vec::new();
        for source in &checkout.sources {
            if let Some(instance) = checkout.store_instance_ids.get(&source.connection_id) {
                sources.push(json!({
                    "source": format!("{}{instance}", hotsheet_ticketing::claim_backends::STORE_SOURCE_PREFIX),
                    "provider": source.provider,
                    "connection_id": source.connection_id,
                    "shared": true,
                }));
            }
            sources.push(json!({
                "source": source.connection_id,
                "provider": source.provider,
                "connection_id": source.connection_id,
                "shared": false,
            }));
        }
        Ok(Self {
            home: state.machine_home().to_path_buf(),
            project: Some(PathBuf::from(&checkout.root)),
            sources,
        })
    }

    fn run<T>(
        &self,
        work: impl FnOnce(
            &BackendAdmin<'_, hotsheet_ticketing::ScopedOsKeychain>,
        ) -> Result<T, AdminError>,
    ) -> Result<T, ApiError> {
        let secrets = OsKeychain::at(&self.home);
        let admin = BackendAdmin::new(&self.home, self.project.as_deref(), &secrets)
            .with_plugin_trust(PluginTrust::RequireApproved);
        work(&admin).map_err(error)
    }

    /// The scope a write goes to: the machine on a machine route; the project, or the
    /// machine when asked, on a checkout route.
    fn write_scope(&self, query: &ScopeQuery) -> Result<WriteScope, ApiError> {
        match (&self.project, query.scope.as_deref()) {
            (None, None | Some("machine")) => Ok(WriteScope::Machine),
            (None, Some(_)) => Err(error(AdminError {
                code: "invalid",
                message:
                    "the machine route writes the machine scope; use a checkout route for a project"
                        .into(),
            })),
            (Some(_), None) => Ok(WriteScope::Project),
            (Some(_), Some(scope)) => WriteScope::parse(scope).map_err(error),
        }
    }
}

fn list(target: &Target) -> Result<Json<Value>, ApiError> {
    let mut view = target.run(|admin| admin.list())?;
    if target.project.is_some() {
        view["sources_available"] = Value::Array(target.sources.clone());
    }
    Ok(Json(view))
}

fn put_configuration(
    target: &Target,
    query: &ScopeQuery,
    id: String,
    body: ConfigurationWrite,
) -> Result<Json<Value>, ApiError> {
    let scope = target.write_scope(query)?;
    let offline = match body.offline.as_deref() {
        Some(text) => parse_offline(text).map_err(error)?,
        None => hotsheet_resource_claims::OfflinePolicy::FailClosed,
    };
    let request = AddConfiguration {
        id,
        kind: body.kind,
        settings: body.settings.into_iter().collect(),
        credential: body.credential,
        no_key: body.no_key,
        offline,
    };
    target.run(|admin| admin.add(scope, &request)).map(Json)
}

fn delete_configuration(
    target: &Target,
    query: &ScopeQuery,
    id: &str,
) -> Result<Json<Value>, ApiError> {
    let scope = target.write_scope(query)?;
    target.run(|admin| admin.remove(scope, id)).map(Json)
}

fn test(target: &Target, id: &str) -> Result<Json<Value>, ApiError> {
    let report = target.run(|admin| admin.test(id))?;
    serde_json::to_value(report)
        .map(Json)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn key(target: &Target, id: &str, body: KeyWrite) -> Result<Json<Value>, ApiError> {
    match (body.action.as_str(), body.key) {
        ("generate", None) => target.run(|admin| admin.generate_key(id)).map(Json),
        ("import", Some(key)) => target.run(|admin| admin.import_key(id, &key)).map(Json),
        ("export", _) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!(
                "unsupported: a configuration key is never returned over HTTP; run `hotsheet-cli resource backend key {id} --export` on this machine"
            ),
        )
        .with_code("unsupported")),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid: action is generate (no key) or import (with key)",
        )
        .with_code("invalid")),
    }
}

fn put_namespace(
    target: &Target,
    query: &ScopeQuery,
    namespace: &str,
    body: &NamespaceWrite,
) -> Result<Json<Value>, ApiError> {
    let scope = target.write_scope(query)?;
    target
        .run(|admin| admin.bind_namespace(scope, namespace, &body.configuration))
        .map(Json)
}

fn delete_namespace(
    target: &Target,
    query: &ScopeQuery,
    namespace: &str,
) -> Result<Json<Value>, ApiError> {
    let scope = target.write_scope(query)?;
    target
        .run(|admin| admin.unbind_namespace(scope, namespace))
        .map(Json)
}

fn put_source(
    target: &Target,
    query: &ScopeQuery,
    source: &str,
    body: SourceWrite,
) -> Result<Json<Value>, ApiError> {
    let scope = target.write_scope(query)?;
    let target_configuration = match (body.configuration, body.like) {
        (Some(configuration), None) => SourceTarget::Backend(configuration),
        (None, Some(like)) => SourceTarget::Like(like),
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid: name exactly one of configuration or like",
            )
            .with_code("invalid"));
        }
    };
    target
        .run(|admin| admin.bind_source(scope, source, &target_configuration))
        .map(Json)
}

fn delete_source(
    target: &Target,
    query: &ScopeQuery,
    source: &str,
) -> Result<Json<Value>, ApiError> {
    let scope = target.write_scope(query)?;
    target
        .run(|admin| admin.unbind_source(scope, source))
        .map(Json)
}

// ---- machine scope: /resource-claim-backends ------------------------------------------

pub(crate) async fn list_machine_claim_backends(
    State(state): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    list(&Target::machine(&state))
}

pub(crate) async fn put_machine_claim_backend(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ScopeQuery>,
    Json(body): Json<ConfigurationWrite>,
) -> Result<Json<Value>, ApiError> {
    put_configuration(&Target::machine(&state), &query, id, body)
}

pub(crate) async fn delete_machine_claim_backend(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ScopeQuery>,
) -> Result<Json<Value>, ApiError> {
    delete_configuration(&Target::machine(&state), &query, &id)
}

pub(crate) async fn test_machine_claim_backend(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    test(&Target::machine(&state), &id)
}

pub(crate) async fn machine_claim_backend_key(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<KeyWrite>,
) -> Result<Json<Value>, ApiError> {
    key(&Target::machine(&state), &id, body)
}

pub(crate) async fn bind_machine_claim_namespace(
    State(state): State<AppState>,
    Path(namespace): Path<String>,
    Query(query): Query<ScopeQuery>,
    Json(body): Json<NamespaceWrite>,
) -> Result<Json<Value>, ApiError> {
    put_namespace(&Target::machine(&state), &query, &namespace, &body)
}

pub(crate) async fn unbind_machine_claim_namespace(
    State(state): State<AppState>,
    Path(namespace): Path<String>,
    Query(query): Query<ScopeQuery>,
) -> Result<Json<Value>, ApiError> {
    delete_namespace(&Target::machine(&state), &query, &namespace)
}

pub(crate) async fn bind_machine_claim_source(
    State(state): State<AppState>,
    Path(source): Path<String>,
    Query(query): Query<ScopeQuery>,
    Json(body): Json<SourceWrite>,
) -> Result<Json<Value>, ApiError> {
    put_source(&Target::machine(&state), &query, &source, body)
}

pub(crate) async fn unbind_machine_claim_source(
    State(state): State<AppState>,
    Path(source): Path<String>,
    Query(query): Query<ScopeQuery>,
) -> Result<Json<Value>, ApiError> {
    delete_source(&Target::machine(&state), &query, &source)
}

// ---- checkout scope: /checkouts/{reference}/resource-claim-backends ---------------------

pub(crate) async fn list_checkout_claim_backends(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<Value>, ApiError> {
    list(&Target::checkout(&state, &reference)?)
}

pub(crate) async fn put_checkout_claim_backend(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
    Json(body): Json<ConfigurationWrite>,
) -> Result<Json<Value>, ApiError> {
    put_configuration(&Target::checkout(&state, &reference)?, &query, id, body)
}

pub(crate) async fn delete_checkout_claim_backend(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
) -> Result<Json<Value>, ApiError> {
    delete_configuration(&Target::checkout(&state, &reference)?, &query, &id)
}

pub(crate) async fn test_checkout_claim_backend(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    test(&Target::checkout(&state, &reference)?, &id)
}

pub(crate) async fn checkout_claim_backend_key(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Json(body): Json<KeyWrite>,
) -> Result<Json<Value>, ApiError> {
    key(&Target::checkout(&state, &reference)?, &id, body)
}

pub(crate) async fn bind_checkout_claim_namespace(
    State(state): State<AppState>,
    Path((reference, namespace)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
    Json(body): Json<NamespaceWrite>,
) -> Result<Json<Value>, ApiError> {
    put_namespace(
        &Target::checkout(&state, &reference)?,
        &query,
        &namespace,
        &body,
    )
}

pub(crate) async fn unbind_checkout_claim_namespace(
    State(state): State<AppState>,
    Path((reference, namespace)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
) -> Result<Json<Value>, ApiError> {
    delete_namespace(&Target::checkout(&state, &reference)?, &query, &namespace)
}

pub(crate) async fn bind_checkout_claim_source(
    State(state): State<AppState>,
    Path((reference, source)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
    Json(body): Json<SourceWrite>,
) -> Result<Json<Value>, ApiError> {
    put_source(
        &Target::checkout(&state, &reference)?,
        &query,
        &source,
        body,
    )
}

pub(crate) async fn unbind_checkout_claim_source(
    State(state): State<AppState>,
    Path((reference, source)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
) -> Result<Json<Value>, ApiError> {
    delete_source(&Target::checkout(&state, &reference)?, &query, &source)
}

#[cfg(test)]
#[path = "resource_claim_backends_tests.rs"]
mod tests;
