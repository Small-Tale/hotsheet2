//! Authenticated GitHub issue invalidations (HS2-SGQ183) and handoff wakes (HS2-9G7BPD).
//!
//! The signed body supplies only an identity. GitHub is authoritative for issue
//! data, and the existing Git handoff checks remain authoritative for code.

use crate::routes::providers::{connection_credential_error, provider_detail_from_read};
use crate::{ApiError, AppState, ChangeEvent};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::ProviderError;
use hotsheet_ticketing::{ProviderConfigRegistry, ProviderConnection};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub(crate) const MAX_WEBHOOK_BYTES: usize = 256 * 1024;
pub(crate) const HANDOFF_PUSH_KIND: &str = "site_handoff_push";
/// HS2-SHA5NM: a verified pull request, review or check suite delivery for a linked code
/// origin. The event carries only `<owner>/<name>#<number>`; the integrator re-reads.
pub(crate) const PULL_REQUEST_KIND: &str = "pull_request_changed";
/// The pull request events a code-origin webhook selects (HS2-SHA5NM).
const PULL_REQUEST_EVENTS: [&str; 3] = ["pull_request", "pull_request_review", "check_suite"];
const MAX_DELIVERIES: usize = 1024;
const DELIVERY_TTL: Duration = Duration::from_secs(24 * 60 * 60);

fn secret_proof(secret: &[u8]) -> [u8; 32] {
    Sha256::digest(secret).into()
}

#[derive(Clone, Default)]
pub(crate) struct DeliveryState(Arc<Mutex<RecentDeliveries>>);

#[derive(Default)]
struct RecentDeliveries {
    seen: HashMap<String, Instant>,
    order: VecDeque<(String, Instant)>,
    /// Latest authoritative revision emitted for one qualified provider issue.
    revisions: HashMap<String, String>,
    /// Process-local proof tied to the actual HMAC key bytes, not only its name.
    verified_sources: HashMap<String, [u8; 32]>,
    /// HS2-SFQ7C0: the metadata of each verified source, mirrored for the coordinator.
    watch_proofs: HashMap<String, hotsheet_ticketing::watch_proofs::WatchProof>,
}

/// Shared by every signed provider route (GitHub, and Jira/GitLab under HS2-J3N1TR);
/// every key is scoped by connection id.
impl DeliveryState {
    pub(crate) fn reserve(&self, key: &str) -> bool {
        let mut recent = self.0.lock_or_recover();
        let now = Instant::now();
        while recent.order.front().is_some_and(|(oldest, recorded)| {
            recent
                .seen
                .get(oldest)
                .is_none_or(|at| at != recorded || now.duration_since(*at) >= DELIVERY_TTL)
                || recent.order.len() >= MAX_DELIVERIES
        }) {
            if let Some((oldest, recorded)) = recent.order.pop_front()
                && recent.seen.get(&oldest) == Some(&recorded)
            {
                recent.seen.remove(&oldest);
            }
        }
        if recent.seen.contains_key(key) {
            return false;
        }
        recent.order.push_back((key.to_owned(), now));
        recent.seen.insert(key.to_owned(), now);
        true
    }

    fn retry(&self, key: &str) {
        self.0.lock_or_recover().seen.remove(key);
    }

    fn newer_revision(&self, issue: &str, revision: &str) -> bool {
        let mut recent = self.0.lock_or_recover();
        if recent
            .revisions
            .get(issue)
            .is_some_and(|old| old.as_str() >= revision)
        {
            return false;
        }
        // This map cannot outgrow the delivery ring under a flood of distinct issues.
        if recent.revisions.len() >= MAX_DELIVERIES {
            recent.revisions.clear();
        }
        recent
            .revisions
            .insert(issue.to_owned(), revision.to_owned());
        true
    }

    /// HS2-J3N1TR: advance an issue to a later instant, or to different notes at the
    /// same instant. An older or identical re-read is a stale or replayed delivery.
    pub(crate) fn advance_revision(&self, issue: &str, at: &str, fingerprint: &str) -> bool {
        let mut recent = self.0.lock_or_recover();
        if let Some((old_at, old_fingerprint)) = recent
            .revisions
            .get(issue)
            .and_then(|old| old.split_once('|'))
            && (old_at > at || (old_at == at && old_fingerprint == fingerprint))
        {
            return false;
        }
        if recent.revisions.len() >= MAX_DELIVERIES {
            recent.revisions.clear();
        }
        recent
            .revisions
            .insert(issue.to_owned(), format!("{at}|{fingerprint}"));
        true
    }

    #[cfg(test)]
    pub(crate) fn mark_verified(&self, source_key: &str, secret: &[u8]) {
        let mut recent = self.0.lock_or_recover();
        if recent.verified_sources.len() >= MAX_DELIVERIES {
            recent.verified_sources.clear();
            recent.watch_proofs.clear();
        }
        recent
            .verified_sources
            .insert(source_key.to_owned(), secret_proof(secret));
    }

    /// HS2-SFQ7C0: [`Self::mark_verified`] plus the source's metadata-only proof. Returns
    /// whether the published proof set changed (a new source, or a bounded-map reset).
    fn mark_verified_proof(
        &self,
        source_key: &str,
        secret: &[u8],
        proof: hotsheet_ticketing::watch_proofs::WatchProof,
    ) -> bool {
        let mut recent = self.0.lock_or_recover();
        let mut changed = false;
        if recent.verified_sources.len() >= MAX_DELIVERIES {
            recent.verified_sources.clear();
            changed = !recent.watch_proofs.is_empty();
            recent.watch_proofs.clear();
        }
        recent
            .verified_sources
            .insert(source_key.to_owned(), secret_proof(secret));
        if !recent.watch_proofs.contains_key(source_key) {
            recent.watch_proofs.insert(source_key.to_owned(), proof);
            changed = true;
        }
        changed
    }

    /// The metadata of every source verified during this process.
    fn watch_proofs(&self) -> Vec<hotsheet_ticketing::watch_proofs::WatchProof> {
        self.0
            .lock_or_recover()
            .watch_proofs
            .values()
            .cloned()
            .collect()
    }

    pub(crate) fn verified(&self, source_key: &str, secret: &[u8]) -> bool {
        self.0
            .lock_or_recover()
            .verified_sources
            .get(source_key)
            .is_some_and(|proof| proof == &secret_proof(secret))
    }

    fn unverify_connection(&self, connection_id: &str) {
        let prefix = format!("{connection_id}:");
        let mut recent = self.0.lock_or_recover();
        recent
            .verified_sources
            .retain(|key, _| !key.starts_with(&prefix));
        recent
            .watch_proofs
            .retain(|_, proof| proof.connection_id != connection_id);
    }
}

/// A disconnected HTTP caller must not strand a reserved delivery while its
/// provider read continues on the blocking pool.
pub(crate) struct DeliveryReservation {
    deliveries: DeliveryState,
    key: String,
    committed: bool,
}

impl DeliveryReservation {
    pub(crate) fn new(deliveries: &DeliveryState, key: String) -> Self {
        Self {
            deliveries: deliveries.clone(),
            key,
            committed: false,
        }
    }

    pub(crate) fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for DeliveryReservation {
    fn drop(&mut self) {
        if !self.committed {
            self.deliveries.retry(&self.key);
        }
    }
}

pub(crate) fn forget_connection(state: &AppState, connection_id: &str) {
    state.webhook_deliveries.unverify_connection(connection_id);
    publish_watch_proofs(state);
}

/// HS2-SFQ7C0: a signed delivery from `connection`, verified with `secret_ref`, was
/// re-read during this process. Records the in-memory proof `watch` reads and mirrors
/// the process's metadata-only proof set for the coordinator's coverage report.
pub(crate) fn mark_watch_verified(
    state: &AppState,
    connection: &ProviderConnection,
    secret_ref: &str,
    secret: &[u8],
) {
    let key = format!("{}:{}:{secret_ref}", connection.id, connection.locator);
    let proof = hotsheet_ticketing::watch_proofs::WatchProof {
        connection_id: connection.id.clone(),
        provider: connection.provider.to_string(),
        locator: connection.locator.clone(),
        secret_ref: secret_ref.to_owned(),
        verified_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_default(),
    };
    if state
        .webhook_deliveries
        .mark_verified_proof(&key, secret, proof)
    {
        publish_watch_proofs(state);
    }
}

/// Mirror this process's proof set to `<machine home>/coordination-watch/<pid>.json`.
/// A failed write leaves the coordinator fail-closed (the source stays uncovered).
fn publish_watch_proofs(state: &AppState) {
    if let Err(error) = hotsheet_ticketing::watch_proofs::publish(
        state.machine_home(),
        std::process::id(),
        &state.webhook_deliveries.watch_proofs(),
    ) {
        tracing::warn!(%error, "could not publish webhook watch proofs for coordination");
    }
}

#[derive(Serialize)]
pub(crate) struct WebhookReceipt {
    pub(crate) accepted: bool,
    pub(crate) duplicate: bool,
    pub(crate) cursor: u64,
}

#[derive(Deserialize)]
pub(crate) struct WebhookSetupBody {
    /// Name of an existing machine secret, set with `hotsheet-cli key set`.
    secret_ref: String,
}

#[derive(Serialize)]
pub(crate) struct WebhookSetup {
    pub(crate) path: String,
    pub(crate) secret_ref: Option<String>,
    pub(crate) events: &'static [&'static str],
    pub(crate) content_type: &'static str,
    pub(crate) configured: bool,
    /// Successful authenticated delivery was observed during this server process.
    pub(crate) active: bool,
}

fn setup_provider_error(error: ProviderError) -> ApiError {
    match error {
        ProviderError::Endpoint(error) => ApiError::new(StatusCode::CONFLICT, error.to_string()),
        ProviderError::UnknownConnection(_) => {
            ApiError::new(StatusCode::NOT_FOUND, "GitHub source unavailable")
        }
        other => ApiError::new(StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
    }
}

/// HS2-6H8ZY6: call only after linkage lookup, retaining the SAME selected read
/// across the actual key lookup. None preserves unavailable-key readiness behavior.
pub(crate) fn hook_secret<S: hotsheet_ticketing::SecretStore>(
    read: &hotsheet_extsync::ConnectionRead<'_, S>,
    keys: &hotsheet_ticketing::KeyRegistry<S>,
    reference: &str,
) -> Result<Option<String>, ApiError> {
    read.check().map_err(connection_credential_error)?;
    let secret = keys.get(reference);
    read.check().map_err(connection_credential_error)?;
    Ok(secret.ok())
}

fn setup(state: &AppState, connection_id: &str) -> Result<WebhookSetup, ApiError> {
    let registry = state.provider_config();
    if crate::provider_webhooks::is_signed_source(&registry, connection_id)? {
        return crate::provider_webhooks::setup(state, &registry, connection_id);
    }
    let snapshot = hotsheet_ticketing::github_endpoint::EndpointRegistry::new(&registry)
        .capture_ordinary(connection_id)
        .map_err(setup_provider_error)?;
    setup_from_connection(
        state,
        &registry,
        &state.key_registry(),
        snapshot.connection(),
    )
}

fn setup_from_connection(
    state: &AppState,
    registry: &ProviderConfigRegistry,
    keys: &hotsheet_ticketing::KeyRegistry<impl hotsheet_ticketing::SecretStore>,
    connection: &ProviderConnection,
) -> Result<WebhookSetup, ApiError> {
    // Metadata maintenance may target a disabled source, but pending/malformed
    // records never become ready through the disabled compatibility branch.
    let owner = hotsheet_ticketing::github_endpoint::EndpointRegistry::new(registry);
    let snapshot = owner
        .capture_ordinary(&connection.id)
        .map_err(setup_provider_error)?;
    if snapshot.connection() != connection {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            hotsheet_ticketing::github_endpoint::EndpointError::Conflict.to_string(),
        ));
    }
    let connection_id = &connection.id;
    let secret_ref = connection
        .settings
        .pointer("/webhook/secret")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let mut checkouts = Vec::new();
    let mut resolved_secret = None;
    if !connection.disabled {
        let read = hotsheet_extsync::ConnectionRead::capture(registry, connection, keys)
            .map_err(connection_credential_error)?;
        read.check().map_err(connection_credential_error)?;
        if let Some(name) = secret_ref.as_deref().filter(|name| !name.is_empty()) {
            checkouts = linked_checkouts(state, connection)?;
            if !checkouts.is_empty() {
                resolved_secret = hook_secret(&read, keys, name)?;
            }
        }
    }
    let configured = resolved_secret.is_some();
    let active = configured
        && resolved_secret.as_deref().is_some_and(|secret| {
            state.webhook_deliveries.verified(
                &format!(
                    "{connection_id}:{}:{}",
                    connection.locator,
                    secret_ref.as_deref().unwrap_or_default()
                ),
                secret.as_bytes(),
            )
        });
    Ok(WebhookSetup {
        path: format!("/webhooks/github/{connection_id}"),
        secret_ref,
        events: if !connection.disabled
            && github_code_source(connection)
            && checkouts.iter().any(|checkout| {
                hotsheet_orchestration::checkout_github_origin_matches(
                    checkout,
                    &connection.locator,
                )
            }) {
            &[
                "issues",
                "issue_comment",
                "push",
                "pull_request",
                "pull_request_review",
                "check_suite",
            ]
        } else {
            &["issues", "issue_comment"]
        },
        content_type: "application/json",
        configured,
        active,
    })
}

fn linked_checkout(state: &AppState, connection: &ProviderConnection) -> Result<bool, ApiError> {
    linked_checkouts(state, connection).map(|checkouts| !checkouts.is_empty())
}

pub(crate) fn linked_checkouts(
    state: &AppState,
    connection: &ProviderConnection,
) -> Result<Vec<hotsheet_ticketing::checkouts::Checkout>, ApiError> {
    state
        .checkout_registry
        .list()
        .map(|checkouts| {
            checkouts
                .into_iter()
                .filter(|checkout| {
                    checkout.source(&connection.id).is_some_and(|source| {
                        source.provider == connection.provider
                            && source.locator == connection.locator
                    })
                })
                .collect()
        })
        .map_err(|error| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))
}

/// v1 uses the public GitHub Issues source. The same owner/name on an enterprise
/// API is a different repository, even when both were configured by the host.
fn github_code_source(connection: &ProviderConnection) -> bool {
    connection.settings.get("api_base").is_none_or(|value| {
        value
            .as_str()
            .is_some_and(|base| base.trim_end_matches('/') == "https://api.github.com")
    })
}

/// A capability becomes truthful only after a signed delivery from this exact
/// configured source succeeded during the current server process.
pub(crate) fn watch_ready(state: &AppState, connection: &ProviderConnection) -> bool {
    let registry = state.provider_config();
    let keys = state.key_registry();
    watch_ready_with(state, connection, &registry, &keys)
}

fn watch_ready_with(
    state: &AppState,
    connection: &ProviderConnection,
    registry: &ProviderConfigRegistry,
    keys: &hotsheet_ticketing::KeyRegistry<impl hotsheet_ticketing::SecretStore>,
) -> bool {
    if connection.is_provider(ProviderKind::Jira) || connection.is_provider(ProviderKind::GitLab) {
        return crate::provider_webhooks::watch_ready_with(state, connection, registry, keys);
    }
    if !connection.is_provider(ProviderKind::GitHub) || connection.disabled {
        return false;
    }
    let Some(secret_ref) = connection
        .settings
        .pointer("/webhook/secret")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
    else {
        return false;
    };
    let Ok(read) = hotsheet_extsync::ConnectionRead::capture(registry, connection, keys) else {
        return false;
    };
    if read.check().is_err() || !linked_checkout(state, connection).unwrap_or(false) {
        return false;
    }
    let source_key = format!("{}:{}:{secret_ref}", connection.id, connection.locator);
    let Ok(Some(secret)) = hook_secret(&read, keys, secret_ref) else {
        return false;
    };
    state
        .webhook_deliveries
        .verified(&source_key, secret.as_bytes())
}

#[cfg(test)]
pub(crate) mod admission_tests;

/// Protected, idempotent setup endpoint. It never accepts or returns the secret value.
pub(crate) async fn configure(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
    Json(body): Json<WebhookSetupBody>,
) -> Result<Json<WebhookSetup>, ApiError> {
    if body.secret_ref.trim() != body.secret_ref || body.secret_ref.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid webhook key reference",
        ));
    }
    tokio::task::spawn_blocking(move || {
        let registry = state.provider_config();
        let keys = state.key_registry();
        if crate::provider_webhooks::is_signed_source(&registry, &connection_id)? {
            return crate::provider_webhooks::configure_sync(
                &state,
                &registry,
                &keys,
                &connection_id,
                &body.secret_ref,
            )
            .map(Json);
        }
        let configured =
            hotsheet_extsync::configure_webhook(&registry, &keys, &connection_id, &body.secret_ref)
                .map_err(|error| match error {
                    hotsheet_extsync::WebhookSetupError::Provider(ProviderError::Endpoint(
                        error,
                    )) => ApiError::new(StatusCode::CONFLICT, error.to_string()),
                    hotsheet_extsync::WebhookSetupError::Provider(
                        ProviderError::UnknownConnection(_),
                    ) => ApiError::new(StatusCode::NOT_FOUND, "GitHub source unavailable"),
                    hotsheet_extsync::WebhookSetupError::Provider(ProviderError::Conflict {
                        message,
                        ..
                    }) => ApiError::new(StatusCode::BAD_REQUEST, message),
                    hotsheet_extsync::WebhookSetupError::KeyUnavailable => {
                        ApiError::new(StatusCode::BAD_REQUEST, "webhook key reference unavailable")
                    }
                    other => ApiError::new(StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
                })?;
        if configured.previous_ref.as_deref() != Some(body.secret_ref.as_str()) {
            forget_connection(&state, &connection_id);
        }
        setup_from_connection(&state, &registry, &keys, &configured.connection).map(Json)
    })
    .await
    .map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "GitHub setup task unavailable",
        )
    })?
}

pub(crate) async fn setup_instructions(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
) -> Result<Json<WebhookSetup>, ApiError> {
    tokio::task::spawn_blocking(move || setup(&state, &connection_id).map(Json))
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "GitHub setup task unavailable",
            )
        })?
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, ApiError> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, format!("missing {name}")))
}

/// `POST /webhooks/github/{connection_id}`. A public route with its own source-specific
/// authentication; it does not accept the local Hot Sheet bearer as a substitute.
pub(crate) async fn receive(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<WebhookReceipt>, ApiError> {
    // All borrowed registry/key/proof contexts live inside this one owned
    // blocking task, including authentication and the synchronous provider read.
    tokio::task::spawn_blocking(move || receive_sync(&state, connection_id, headers, body))
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "GitHub re-read task unavailable",
            )
        })?
}

enum Delivery {
    Issue(hotsheet_extsync::github::GitHubWebhook),
    Push {
        repository: String,
        branch: String,
    },
    /// HS2-SHA5NM: the identities of the pull requests a delivery changed.
    PullRequests {
        repository: String,
        numbers: Vec<u64>,
    },
}

impl Delivery {
    fn matches_repository(&self, repository: &str) -> bool {
        match self {
            Self::Issue(issue) => issue.repository == repository,
            Self::Push {
                repository: name, ..
            }
            | Self::PullRequests {
                repository: name, ..
            } => name.eq_ignore_ascii_case(repository),
        }
    }
}

/// HS2-SHA5NM: the repository and pull request numbers of a `pull_request`,
/// `pull_request_review` or completed `check_suite` delivery. Nothing else is read.
fn parse_pull_requests(event: &str, body: &[u8]) -> Option<Option<Delivery>> {
    #[derive(Deserialize)]
    struct Repository {
        full_name: String,
    }
    #[derive(Deserialize)]
    struct Number {
        number: u64,
    }
    #[derive(Deserialize)]
    struct Suite {
        #[serde(default)]
        pull_requests: Vec<Number>,
    }
    #[derive(Deserialize)]
    struct Payload {
        #[serde(default)]
        action: String,
        repository: Repository,
        #[serde(default)]
        pull_request: Option<Number>,
        #[serde(default)]
        check_suite: Option<Suite>,
    }
    let payload: Payload = serde_json::from_slice(body).ok()?;
    let numbers: Vec<u64> = match event {
        "pull_request" | "pull_request_review" => payload
            .pull_request
            .into_iter()
            .map(|pr| pr.number)
            .collect(),
        // Only a finished suite can change whether a pull request may merge.
        "check_suite" if payload.action == "completed" => payload
            .check_suite?
            .pull_requests
            .into_iter()
            .map(|pr| pr.number)
            .collect(),
        "check_suite" => return Some(None),
        _ => return None,
    };
    if numbers.contains(&0) {
        return None;
    }
    Some((!numbers.is_empty()).then_some(Delivery::PullRequests {
        repository: payload.repository.full_name,
        numbers,
    }))
}

fn parse_delivery(event: &str, body: &[u8]) -> Result<Option<Delivery>, ApiError> {
    let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "invalid GitHub webhook body");
    if PULL_REQUEST_EVENTS.contains(&event) {
        return parse_pull_requests(event, body).ok_or_else(invalid);
    }
    if event != "push" {
        return hotsheet_extsync::github::parse_webhook(event, body)
            .map(|issue| issue.map(Delivery::Issue))
            .map_err(|_| invalid());
    }
    #[derive(Deserialize)]
    struct Repository {
        full_name: String,
    }
    #[derive(Deserialize)]
    struct Push {
        repository: Repository,
        #[serde(rename = "ref")]
        reference: String,
        deleted: bool,
    }
    let push: Push = serde_json::from_slice(body).map_err(|_| invalid())?;
    let Some(branch) = push
        .reference
        .strip_prefix("refs/heads/")
        .filter(|branch| !branch.is_empty() && !push.deleted)
    else {
        return Ok(None);
    };
    Ok(Some(Delivery::Push {
        repository: push.repository.full_name,
        branch: branch.to_owned(),
    }))
}

/// HS2-SHA5NM: wake the integrators of every linked checkout whose code origin is this
/// repository: record a metadata-only signal per pull request under the machine home,
/// which a headless `coordination next` wait watches, and emit a `pull_request_changed`
/// event for connected clients. Returns whether any checkout matched.
fn pull_request_wake(
    state: &AppState,
    connection: &ProviderConnection,
    checkouts: &[hotsheet_ticketing::checkouts::Checkout],
    repository: &str,
    numbers: &[u64],
    event: &str,
    delivery: &str,
) -> bool {
    if !github_code_source(connection) {
        return false;
    }
    let matched: Vec<_> = checkouts
        .iter()
        .filter(|checkout| {
            hotsheet_orchestration::checkout_github_origin_matches(checkout, &connection.locator)
        })
        .collect();
    if matched.is_empty() {
        return false;
    }
    let received_at = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default();
    for number in numbers {
        if let Err(error) = hotsheet_ticketing::pr_signals::record(
            state.machine_home(),
            repository,
            *number,
            event,
            delivery,
            &received_at,
        ) {
            tracing::warn!(%error, "could not record a pull request signal for coordination");
        }
        for checkout in &matched {
            state.emit(ChangeEvent {
                cursor: None,
                store: checkout.id.clone(),
                kind: PULL_REQUEST_KIND.into(),
                id: format!("{repository}#{number}"),
                slug: String::new(),
                message: None,
                activity: None,
                assignment: None,
                turn: None,
                live: None,
                milestone: None,
            });
        }
    }
    true
}

fn receive_sync(
    state: &AppState,
    connection_id: String,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<WebhookReceipt>, ApiError> {
    let registry = state.provider_config();
    let keys = state.key_registry();
    let connection = registry
        .load()
        .map_err(|error| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?
        .into_iter()
        .find(|item| {
            item.id == connection_id && item.is_provider(ProviderKind::GitHub) && !item.disabled
        })
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "GitHub source unavailable"))?;
    let read = hotsheet_extsync::ConnectionRead::capture(&registry, &connection, &keys)
        .map_err(connection_credential_error)?;
    read.check().map_err(connection_credential_error)?;
    let secret_ref = connection
        .settings
        .pointer("/webhook/secret")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "GitHub webhook not configured"))?;
    let checkouts = linked_checkouts(state, &connection)?;
    if checkouts.is_empty() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "GitHub source is not linked to a checkout",
        ));
    }
    let secret = hook_secret(&read, &keys, secret_ref)?
        .ok_or_else(|| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "webhook key unavailable"))?;
    let signature = header(&headers, "x-hub-signature-256")?;
    if !hotsheet_extsync::github::verify_webhook_signature(secret.as_bytes(), &body, signature) {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid webhook signature",
        ));
    }
    let event = header(&headers, "x-github-event")?;
    let Some(delivered) = parse_delivery(event, &body)? else {
        read.check().map_err(connection_credential_error)?;
        return Ok(Json(WebhookReceipt {
            accepted: false,
            duplicate: false,
            cursor: state.event_cursor(),
        }));
    };
    if !delivered.matches_repository(&connection.locator) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "webhook repository does not match source",
        ));
    }
    let delivery = header(&headers, "x-github-delivery")?;
    if delivery.len() > 128
        || !delivery
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid delivery id",
        ));
    }
    let delivery_key = format!("{connection_id}:{delivery}");
    read.check().map_err(connection_credential_error)?;
    if !state.webhook_deliveries.reserve(&delivery_key) {
        return Ok(Json(WebhookReceipt {
            accepted: false,
            duplicate: true,
            cursor: state.event_cursor(),
        }));
    }
    let mut reservation = DeliveryReservation::new(&state.webhook_deliveries, delivery_key.clone());
    let invalidation = match delivered {
        Delivery::Issue(invalidation) => invalidation,
        Delivery::PullRequests {
            repository,
            numbers,
        } => {
            let accepted = pull_request_wake(
                state,
                &connection,
                &checkouts,
                &repository,
                &numbers,
                event,
                delivery,
            );
            read.check().map_err(connection_credential_error)?;
            reservation.commit();
            return Ok(Json(WebhookReceipt {
                accepted,
                duplicate: false,
                cursor: state.event_cursor(),
            }));
        }
        Delivery::Push { branch, .. } => {
            let mut wakes = Vec::new();
            if github_code_source(&connection) {
                for checkout in checkouts.iter().filter(|checkout| {
                    hotsheet_orchestration::checkout_github_origin_matches(
                        checkout,
                        &connection.locator,
                    )
                }) {
                    wakes.extend(
                        hotsheet_orchestration::hosted_handoff_push_tickets(checkout, &branch)
                            .into_iter()
                            .map(|ticket| (checkout.id.as_str(), ticket)),
                    );
                }
            }
            read.check().map_err(connection_credential_error)?;
            let accepted = !wakes.is_empty();
            for (checkout, ticket) in wakes {
                state.emit(ChangeEvent {
                    cursor: None,
                    store: checkout.into(),
                    kind: HANDOFF_PUSH_KIND.into(),
                    id: ticket.qualified(),
                    slug: String::new(),
                    message: None,
                    activity: None,
                    assignment: None,
                    turn: None,
                    live: None,
                    milestone: None,
                });
            }
            reservation.commit();
            return Ok(Json(WebhookReceipt {
                accepted,
                duplicate: false,
                cursor: state.event_cursor(),
            }));
        }
    };
    let issue_key = format!("{connection_id}:{}", invalidation.native_id);
    // The signed issue update time lets a delayed delivery be rejected after a newer one.
    let signed_updated_at = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|value| {
            value
                .pointer("/issue/updated_at")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "missing issue update time"))?;
    let signed_at = OffsetDateTime::parse(&signed_updated_at, &Rfc3339)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid issue update time"))?;
    if signed_at > OffsetDateTime::now_utc() + time::Duration::minutes(5) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "future issue update time",
        ));
    }
    let provider = provider_detail_from_read(state, &read)?;
    read.check().map_err(connection_credential_error)?;
    let authoritative = provider.get(&invalidation.native_id);
    // Check before selecting any success/deletion/revision branch. A failed
    // check leaves the reservation retryable through its existing Drop owner.
    read.check().map_err(connection_credential_error)?;
    let ticket = match authoritative {
        Ok(ticket) => ticket,
        Err(ProviderError::NotFound { .. })
            if event == "issues" && invalidation.action == "deleted" =>
        {
            // The authoritative 404 confirms removal. There is no issue revision to
            // compare after deletion; the signed delivery id prevents a duplicate.
            read.check().map_err(connection_credential_error)?;
            mark_watch_verified(state, &connection, secret_ref, secret.as_bytes());
            state.emit(ChangeEvent {
                live: None,
                cursor: None,
                store: connection_id,
                kind: "deleted".into(),
                id: invalidation.native_id,
                slug: issue_key,
                message: None,
                activity: None,
                assignment: None,
                turn: None,
                milestone: None,
            });
            reservation.commit();
            return Ok(Json(WebhookReceipt {
                accepted: true,
                duplicate: false,
                cursor: state.event_cursor(),
            }));
        }
        Err(error) => {
            state.webhook_deliveries.retry(&delivery_key);
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                format!("GitHub re-read failed: {error}"),
            ));
        }
    };
    let authoritative_at = OffsetDateTime::parse(&ticket.updated_at, &Rfc3339).map_err(|_| {
        state.webhook_deliveries.retry(&delivery_key);
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "GitHub returned an invalid revision",
        )
    })?;
    if signed_at > authoritative_at {
        state.webhook_deliveries.retry(&delivery_key);
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "GitHub returned an older revision",
        ));
    }
    if signed_at < authoritative_at {
        read.check().map_err(connection_credential_error)?;
        mark_watch_verified(state, &connection, secret_ref, secret.as_bytes());
        reservation.commit();
        return Ok(Json(WebhookReceipt {
            accepted: false,
            duplicate: false,
            cursor: state.event_cursor(),
        }));
    }
    // One final as-of check precedes the contiguous no-I/O effect bundle;
    // these independent caches/events are not a cross-file transaction.
    read.check().map_err(connection_credential_error)?;
    let fresh = state
        .webhook_deliveries
        .newer_revision(&issue_key, &ticket.updated_at);
    mark_watch_verified(state, &connection, secret_ref, secret.as_bytes());
    if fresh {
        state.emit(ChangeEvent {
            live: None,
            cursor: None,
            store: connection_id,
            kind: "changed".into(),
            id: invalidation.native_id,
            slug: ticket.slug,
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        });
    }
    reservation.commit();
    Ok(Json(WebhookReceipt {
        accepted: fresh,
        duplicate: !fresh,
        cursor: state.event_cursor(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_sgq183_delivery_ids_and_revisions_are_bounded_and_source_scoped() {
        let deliveries = DeliveryState::default();
        assert!(deliveries.reserve("source-a:delivery-1"));
        assert!(!deliveries.reserve("source-a:delivery-1"));
        assert!(deliveries.reserve("source-b:delivery-1"));
        assert!(deliveries.newer_revision("source-a:7", "2026-10-30T00:00:00Z"));
        assert!(!deliveries.newer_revision("source-a:7", "2026-10-29T00:00:00Z"));
        assert!(deliveries.newer_revision("source-b:7", "2026-10-29T00:00:00Z"));
        deliveries.retry("source-a:delivery-1");
        assert!(deliveries.reserve("source-a:delivery-1"));
        for index in 0..(MAX_DELIVERIES * 2) {
            assert!(deliveries.reserve(&format!("source-a:{index}")));
        }
        let recent = deliveries.0.lock_or_recover();
        assert!(recent.seen.len() <= MAX_DELIVERIES);
        assert!(recent.order.len() <= MAX_DELIVERIES);
        assert!(recent.revisions.len() <= MAX_DELIVERIES);
    }

    #[test]
    fn hs2_sfq7c0_proof_set_changes_only_on_new_or_forgotten_sources() {
        let deliveries = DeliveryState::default();
        let proof = |id: &str| hotsheet_ticketing::watch_proofs::WatchProof {
            connection_id: id.into(),
            provider: "github".into(),
            locator: "synthetic/repo".into(),
            secret_ref: "hook-ref".into(),
            verified_at: "2026-12-19T00:00:00Z".into(),
        };
        let key = |id: &str| format!("{id}:synthetic/repo:hook-ref");
        assert!(deliveries.mark_verified_proof(&key("a"), b"synthetic", proof("a")));
        // A later delivery from the same source republishes nothing.
        assert!(!deliveries.mark_verified_proof(&key("a"), b"synthetic", proof("a")));
        assert!(deliveries.mark_verified_proof(&key("b"), b"synthetic", proof("b")));
        assert!(deliveries.verified(&key("a"), b"synthetic"));
        deliveries.unverify_connection("a");
        assert!(!deliveries.verified(&key("a"), b"synthetic"));
        let left: Vec<_> = deliveries
            .watch_proofs()
            .into_iter()
            .map(|proof| proof.connection_id)
            .collect();
        assert_eq!(left, ["b"]);
    }

    #[test]
    fn hs2_sgq183_rotating_key_value_revokes_watch_proof() {
        let deliveries = DeliveryState::default();
        let source = "github-synthetic:owner/repo:hook-ref";
        deliveries.mark_verified(source, b"first synthetic key");
        assert!(deliveries.verified(source, b"first synthetic key"));
        assert!(!deliveries.verified(source, b"rotated synthetic key"));
        deliveries.mark_verified(source, b"rotated synthetic key");
        assert!(deliveries.verified(source, b"rotated synthetic key"));
        assert!(!deliveries.verified(source, b"first synthetic key"));
    }

    #[test]
    fn hs2_sgq183_cancelled_read_releases_delivery_reservation() {
        let deliveries = DeliveryState::default();
        assert!(deliveries.reserve("source:delivery"));
        {
            let _pending = DeliveryReservation::new(&deliveries, "source:delivery".into());
        }
        assert!(deliveries.reserve("source:delivery"));
        let mut accepted = DeliveryReservation::new(&deliveries, "source:delivery".into());
        accepted.commit();
        drop(accepted);
        assert!(!deliveries.reserve("source:delivery"));
    }
}
