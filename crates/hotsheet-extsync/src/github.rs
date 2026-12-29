use hotsheet_sync::LockExt;
use hotsheet_sync::secret::{RedactedHeaders, SecretString};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use hotsheet_model::{CloseReason, NoteKind, Priority, ReviewRequest, Status, Timestamp};
use hotsheet_ticketing::ops::NoteMetadataInput;
use hotsheet_ticketing::{
    ApiNote, ApiTicket, MutationContext, ProviderCapabilities, ProviderConnection,
    ProviderDescriptor, ProviderDraft, ProviderError, ProviderKeysetPage, ProviderMutationTiming,
    ProviderPatch, ProviderTicketPage, ProviderTicketSummary, SortKey, TicketProvider, TicketQuery,
    checkout_order::MergeKey, compare_provider_tickets, filter_provider_ticket_page,
    keyset_page_from_native_pages, keyset_page_from_rows, provider_text_matches, unbounded_query,
};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc2822;

use crate::common::{
    self, MAX_HISTORY_PAGES, NATIVE_KEYSET_PAGE, parse_json, strip_transfer_markers,
    transfer_marker, transfer_suffix,
};
use crate::github_attachments::{self, AttachmentMarker, GitHubAttachmentRepository};
use crate::github_rate_limit::GitHubRateLimitState;
use crate::http_failure::{self, ProviderHttpPolicy};
use crate::note_trailer;
use hotsheet_ticketing::wire::ApiAttachment;

/// HS2-TAG2ZP: bound malformed walks without the device API's small account limit.
const ISSUE_PAGE_REQUEST_LIMIT: usize = 10_000;
/// Coalesce the summary and status-scoped board reads issued together by one project refresh.
const ISSUE_LIST_CACHE_TTL: Duration = Duration::from_secs(10);
/// Reconcile removals, which GitHub's `since` filter cannot report.
const ISSUE_LIST_FULL_REFRESH_INTERVAL: Duration = Duration::from_secs(15 * 60);

const API_VERSION: &str = "2022-11-28";

#[cfg(test)]
#[path = "github_pagination_tests.rs"]
mod pagination_tests;

/// The `hs-group:<id>` label mapping (HS2-PQ4A2C).
#[cfg(test)]
#[path = "github_groups_tests.rs"]
mod groups_tests;

/// Trash labels, restore, and permission-checked permanent deletion (GH-5).
#[path = "github_trash.rs"]
mod trash;

#[derive(Debug, Clone)]
pub struct GitHubConfig {
    pub connection_id: String,
    pub repository: String,
    pub api_base: String,
    pub token: SecretString,
    pub default: bool,
    /// Assets repository for attachments (HS2-HSA64D); attachments are unsupported without one.
    pub attachments: Option<GitHubAttachmentRepository>,
    /// Groups through `hs-group:<id>` labels (HS2-PQ4A2C); off by default.
    pub group_labels: bool,
}

impl GitHubConfig {
    // HS2-FG7ZMF: metadata discovery shares live capabilities without constructing an adapter.
    pub(crate) fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            ticket_prefix: None,
            color: None,
            unverified_recovery: false,
            identity_review_required: false,
            identity_mismatch: false,
            store_unavailable: false,
            connection_id: self.connection_id.clone(),
            provider: "github".into(),
            display_name: format!("GitHub {}", self.repository),
            locator: self.repository.clone(),
            default: self.default,
            capabilities: github_capabilities(self.attachments.is_some(), self.group_labels),
        }
    }

    pub fn new(
        connection_id: impl Into<String>,
        repository: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        Self {
            connection_id: connection_id.into(),
            repository: repository.into(),
            api_base: "https://api.github.com".into(),
            token: SecretString::new(token),
            default: false,
            attachments: None,
            group_labels: false,
        }
    }

    /// Turn on the `hs-group:<id>` label mapping (HS2-PQ4A2C).
    pub fn with_group_labels(mut self, on: bool) -> Self {
        self.group_labels = on;
        self
    }

    /// Enable attachments through an assets repository.
    pub fn with_attachments(mut self, attachments: GitHubAttachmentRepository) -> Self {
        self.attachments = Some(attachments);
        self
    }

    pub fn from_connection(
        connection: &ProviderConnection,
        token: impl Into<String>,
    ) -> Result<Self, ProviderError> {
        if !connection.is_provider(ProviderKind::GitHub) || !connection.locator.contains('/') {
            return Err(ProviderError::Conflict {
                ticket: connection.id.clone(),
                message: "GitHub locator must be 'owner/repository'".into(),
            });
        }
        Ok(Self {
            connection_id: connection.id.clone(),
            repository: connection.locator.clone(),
            api_base: connection
                .settings
                .get("api_base")
                .and_then(Value::as_str)
                .unwrap_or("https://api.github.com")
                .into(),
            token: SecretString::new(token),
            default: connection.default,
            attachments: GitHubAttachmentRepository::from_settings(&connection.settings).map_err(
                |message| ProviderError::Conflict {
                    ticket: connection.id.clone(),
                    message,
                },
            )?,
            group_labels: crate::group_label::enabled(&connection.id, &connection.settings)?,
        })
    }
}

/// `Debug` is hand-written so a `set-cookie` or token header never prints (HS2-CQNE4E).
#[derive(Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

/// A response whose body is kept as raw bytes (provider attachment downloads).
#[derive(Clone)]
pub struct BinaryResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

fn redacted_headers(headers: &HashMap<String, String>) -> RedactedHeaders<'_> {
    RedactedHeaders::sorted(
        headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    )
}

impl std::fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("headers", &redacted_headers(&self.headers))
            .field("body", &self.body)
            .finish()
    }
}

impl std::fmt::Debug for BinaryResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BinaryResponse")
            .field("status", &self.status)
            .field("headers", &redacted_headers(&self.headers))
            .field("body", &format_args!("<{} bytes>", self.body.len()))
            .finish()
    }
}

/// A raw request body with its content type (multipart attachment uploads).
#[derive(Debug, Clone, Copy)]
pub struct RawBody<'a> {
    pub content_type: &'a str,
    pub bytes: &'a [u8],
}

/// Largest provider attachment body read back; matches the server's upload limit.
pub const MAX_PROVIDER_ATTACHMENT_BYTES: usize = 100 * 1024 * 1024;

pub trait GitHubTransport: Send + Sync {
    /// Test transports can opt in after implementing GraphQL response fixtures.
    fn supports_manifest_batching(&self) -> bool {
        false
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String>;

    /// Send a raw body and keep the response as bytes, for providers whose native attachment
    /// APIs take multipart uploads and return file content (GitLab uploads, Jira
    /// attachments; HS2-ENHE8K/HS2-KE18XX). Transports without binary support fail explicitly.
    fn request_raw(
        &self,
        _method: &str,
        _url: &str,
        _headers: &[(&str, String)],
        _body: Option<RawBody<'_>>,
    ) -> Result<BinaryResponse, String> {
        Err("this transport does not support binary requests".into())
    }
}

/// A `multipart/form-data` body with one file part named `field`. The boundary is
/// derived from `boundary_seed` (an attachment id) so a retried upload sends identical bytes.
pub fn multipart_file_body(
    field: &str,
    filename: &str,
    boundary_seed: &str,
    bytes: &[u8],
) -> (String, Vec<u8>) {
    let boundary = format!("----hotsheet-{boundary_seed}");
    let quoted = filename
        .chars()
        .map(|c| match c {
            '"' | '\\' | '\r' | '\n' => '_',
            other => other,
        })
        .collect::<String>();
    let mut body = Vec::with_capacity(bytes.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{quoted}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// Normalized invalidation emitted after the host verifies a GitHub webhook signature.
/// The provider intentionally returns an identity/invalidation, not a mirrored payload;
/// consumers re-read the authoritative issue through [`TicketProvider::get`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubWebhook {
    pub action: String,
    pub native_id: String,
    /// Repository identity from the signed payload; the host binds it to one connection.
    pub repository: String,
}

/// Verify GitHub's SHA-256 webhook signature before parsing any untrusted payload.
/// The comparison examines all 32 digest bytes even when an early byte differs.
pub fn verify_webhook_signature(secret: &[u8], payload: &[u8], signature: &str) -> bool {
    let Some(hex) = signature.strip_prefix("sha256=") else {
        return false;
    };
    if secret.is_empty() || hex.len() != 64 {
        return false;
    }
    let mut supplied = [0_u8; 32];
    for (index, pair) in hex.as_bytes().chunks_exact(2).enumerate() {
        let Some(high) = (pair[0] as char).to_digit(16) else {
            return false;
        };
        let Some(low) = (pair[1] as char).to_digit(16) else {
            return false;
        };
        supplied[index] = ((high << 4) | low) as u8;
    }
    let mut key = [0_u8; 64];
    if secret.len() > key.len() {
        key[..32].copy_from_slice(&Sha256::digest(secret));
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }
    let mut inner = Sha256::new();
    for byte in key {
        inner.update([byte ^ 0x36]);
    }
    inner.update(payload);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    for byte in key {
        outer.update([byte ^ 0x5c]);
    }
    outer.update(inner_digest);
    let expected = outer.finalize();
    let mismatch = expected
        .iter()
        .zip(supplied)
        .fold(0_u8, |difference, (a, b)| difference | (*a ^ b));
    mismatch == 0
}

pub fn parse_webhook(event: &str, payload: &[u8]) -> Result<Option<GitHubWebhook>, ProviderError> {
    if !matches!(event, "issues" | "issue_comment") {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_slice(payload).map_err(|error| ProviderError::Conflict {
            ticket: "github-webhook".into(),
            message: format!("invalid webhook payload: {error}"),
        })?;
    // GitHub sends `issue_comment` for pull requests too; they are outside this
    // Issues source and must not invalidate a ticket (HS2-SGQ183).
    if value
        .pointer("/issue/pull_request")
        .is_some_and(|value| !value.is_null())
    {
        return Ok(None);
    }
    let number = value
        .get("issue")
        .and_then(|issue| issue.get("number"))
        .and_then(Value::as_u64)
        .ok_or_else(|| ProviderError::Conflict {
            ticket: "github-webhook".into(),
            message: "webhook has no issue.number".into(),
        })?;
    let repository = value
        .get("repository")
        .and_then(|repository| repository.get("full_name"))
        .and_then(Value::as_str)
        .filter(|name| {
            name.split_once('/').is_some_and(|(owner, repo)| {
                !owner.is_empty() && !repo.is_empty() && !repo.contains('/')
            })
        })
        .ok_or_else(|| ProviderError::Conflict {
            ticket: "github-webhook".into(),
            message: "webhook has no repository.full_name".into(),
        })?;
    Ok(Some(GitHubWebhook {
        action: value
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("changed")
            .into(),
        native_id: number.to_string(),
        repository: repository.into(),
    }))
}

#[derive(Debug, Default)]
pub struct UreqGitHubTransport;

impl GitHubTransport for UreqGitHubTransport {
    fn supports_manifest_batching(&self) -> bool {
        true
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        let (body, content_type) = match body {
            Some(body) => (body.to_string().into_bytes(), Some("application/json")),
            None => (Vec::new(), None),
        };
        let mut response = send(
            method,
            url,
            headers,
            content_type,
            body,
            Duration::from_secs(30),
        )?;
        let status = response.status().as_u16();
        let response_headers = response_headers(&response);
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|e| e.to_string())?;
        Ok(HttpResponse {
            status,
            headers: response_headers,
            body,
        })
    }

    fn request_raw(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<RawBody<'_>>,
    ) -> Result<BinaryResponse, String> {
        use std::io::Read;
        let (bytes, content_type) = match body {
            Some(body) => (body.bytes.to_vec(), Some(body.content_type)),
            None => (Vec::new(), None),
        };
        let response = send(
            method,
            url,
            headers,
            content_type,
            bytes,
            Duration::from_secs(300),
        )?;
        let status = response.status().as_u16();
        let response_headers = response_headers(&response);
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_PROVIDER_ATTACHMENT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_PROVIDER_ATTACHMENT_BYTES {
            return Err(format!(
                "provider response exceeds {MAX_PROVIDER_ATTACHMENT_BYTES} bytes"
            ));
        }
        Ok(BinaryResponse {
            status,
            headers: response_headers,
            body: bytes,
        })
    }
}

/// One GitHub request over the hotsheet-http baseline (HS2-9ABVDW). An error status is a
/// response the provider reads, so it is not turned into an error here. A body is sent
/// only when there is one, as the ureq 2 transport did.
fn send(
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    content_type: Option<&str>,
    body: Vec<u8>,
    timeout: Duration,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let agent = hotsheet_http::build(
        hotsheet_http::config()
            .http_status_as_error(false)
            .timeout_global(Some(timeout)),
    );
    let mut request = ureq::http::Request::builder().method(method).uri(url);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    if let Some(content_type) = content_type {
        request = request.header("Content-Type", content_type);
    }
    let result = if content_type.is_some() {
        request.body(body).map(|request| agent.run(request))
    } else {
        request.body(()).map(|request| agent.run(request))
    };
    result
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// Response headers by lowercase name; the first value of a repeated header.
fn response_headers(response: &ureq::http::Response<ureq::Body>) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    for name in response.headers().keys() {
        if let Some(value) = hotsheet_http::header(response, name.as_str()) {
            headers
                .entry(name.as_str().to_ascii_lowercase())
                .or_insert_with(|| value.to_string());
        }
    }
    headers
}

#[derive(Clone)]
pub struct GitHubProvider {
    config: GitHubConfig,
    transport: Arc<dyn GitHubTransport>,
    issues_cache: Option<IssueListCache>,
    rate_limit: Option<GitHubRateLimitState>,
}

type IssueListCache = Arc<Mutex<Option<IssueSnapshot>>>;
type GitHubIssuePage = (Vec<GitHubIssue>, Option<String>, Option<OffsetDateTime>);

struct IssueSnapshot {
    checked_at: Instant,
    full_scan_at: Instant,
    /// GitHub's response Date, measured before the walk; avoids rereading a large
    /// set whose newest issue update predates the first snapshot.
    server_watermark: Option<OffsetDateTime>,
    issues: Vec<GitHubIssue>,
}

impl GitHubProvider {
    pub fn new(config: GitHubConfig, transport: Arc<dyn GitHubTransport>) -> Self {
        Self {
            config,
            transport,
            issues_cache: None,
            rate_limit: None,
        }
    }

    pub fn live(config: GitHubConfig) -> Self {
        Self::new(config, Arc::new(UreqGitHubTransport)).with_live_read_state()
    }

    pub(crate) fn for_ticket_source(config: GitHubConfig) -> Self {
        let mut provider = Self::live(config);
        // The installed route fetched each collection before processes were shared.
        // Signed webhook invalidation still runs on the native host path, so keep
        // packaged reads fresh while preserving the machine's rate-limit state.
        provider.issues_cache = None;
        provider
    }

    /// Share live read state across server requests, including custom transports used
    /// by host integration tests.
    pub fn with_live_read_state(mut self) -> Self {
        self.issues_cache = Some(Arc::new(Mutex::new(None)));
        self.rate_limit = Some(GitHubRateLimitState::machine(
            &self.config.api_base,
            self.config.token.expose(),
        ));
        self
    }

    fn endpoint(&self, suffix: &str) -> String {
        format!(
            "{}/repos/{}/{}",
            self.config.api_base.trim_end_matches('/'),
            self.config.repository,
            suffix.trim_start_matches('/')
        )
    }

    fn repository_endpoint(&self, repository: &str, suffix: &str) -> String {
        format!(
            "{}/repos/{repository}/{}",
            self.config.api_base.trim_end_matches('/'),
            suffix.trim_start_matches('/')
        )
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        body: Option<&Value>,
    ) -> Result<HttpResponse, ProviderError> {
        if let Some(remaining) = self
            .rate_limit
            .as_ref()
            .and_then(GitHubRateLimitState::remaining)
        {
            return Err(ProviderError::RateLimited {
                connection_id: self.config.connection_id.clone(),
                retry_after_seconds: Some(remaining),
            });
        }
        let headers = [
            ("Accept", "application/vnd.github+json".into()),
            (
                "Authorization",
                format!("Bearer {}", self.config.token.expose()),
            ),
            ("X-GitHub-Api-Version", API_VERSION.into()),
            ("User-Agent", "hotsheet2".into()),
        ];
        // HS2-CCCC4S: a write may change the issue list whatever its answer, even when the
        // answer never arrives (the request was sent and the connection reset), so the cached
        // list is dropped before the write and again after any outcome below.
        let write = method != "GET" && !url.ends_with("/graphql");
        if write {
            self.invalidate_issue_list();
        }
        let response = self
            .transport
            .request(method, url, &headers, body)
            .map_err(|message| {
                if write {
                    self.invalidate_issue_list();
                }
                http_failure::unavailable(&self.config.connection_id, message)
            })?;
        let response_status = response.status;
        let response_has_sso = response.headers.contains_key("x-github-sso");
        let classified = http_failure::classify_status(
            ProviderHttpPolicy::GitHub,
            &self.config.connection_id,
            url,
            response,
        );
        if write {
            self.invalidate_issue_list();
        }
        match classified {
            Ok(response) => Ok(response),
            Err(ProviderError::RateLimited {
                retry_after_seconds,
                ..
            }) => {
                if let Some(cooldown) = &self.rate_limit {
                    let _ = cooldown.record(retry_after_seconds.unwrap_or(60).max(1));
                }
                Err(ProviderError::RateLimited {
                    connection_id: self.config.connection_id.clone(),
                    retry_after_seconds,
                })
            }
            Err(ProviderError::Authentication {
                connection_id,
                message,
            }) => {
                let message = if response_has_sso {
                    format!(
                        "{message}; authorize Hot Sheet for your SAML organization and try again"
                    )
                } else if response_status == 401 {
                    format!("{message}; sign in with GitHub again")
                } else {
                    message
                };
                Err(ProviderError::Authentication {
                    connection_id,
                    message,
                })
            }
            Err(error) => Err(error),
        }
    }

    fn json<T: for<'de> Deserialize<'de>>(
        &self,
        response: HttpResponse,
    ) -> Result<T, ProviderError> {
        parse_json(
            ProviderHttpPolicy::GitHub,
            &self.config.connection_id,
            &response.body,
        )
    }

    fn issue(&self, native_id: &str) -> Result<GitHubIssue, ProviderError> {
        validate_number(native_id)?;
        let response = self.request("GET", &self.endpoint(&format!("issues/{native_id}")), None)?;
        self.json(response)
    }

    /// Every issue comment, oldest first (HS2-9GS5TS). Comments page in ascending order, so a
    /// single request would drop the newest ones past the first 100 — including the latest
    /// scored note and an `add_note` idempotency marker. A short page ends the list.
    fn comments(&self, native_id: &str) -> Result<Vec<GitHubComment>, ProviderError> {
        const PAGE: usize = 100;
        let mut comments = Vec::new();
        for page in 1..=MAX_HISTORY_PAGES {
            let response = self.request(
                "GET",
                &self.endpoint(&format!(
                    "issues/{native_id}/comments?per_page={PAGE}&page={page}"
                )),
                None,
            )?;
            let batch: Vec<GitHubComment> = self.json(response)?;
            let len = batch.len();
            comments.extend(batch);
            if len < PAGE {
                break;
            }
        }
        Ok(comments)
    }

    /// Every `reopened` issue event, oldest first (HS2-N3RMTV). Issue events page in
    /// ascending order, so read every page; a short page ends the history.
    fn reopen_times(&self, native_id: &str) -> Result<Vec<String>, ProviderError> {
        const PAGE: usize = 100;
        let mut reopens = Vec::new();
        for page in 1..=MAX_HISTORY_PAGES {
            let response = self.request(
                "GET",
                &self.endpoint(&format!(
                    "issues/{native_id}/events?per_page={PAGE}&page={page}"
                )),
                None,
            )?;
            let events: Vec<GitHubIssueEvent> = self.json(response)?;
            let len = events.len();
            reopens.extend(
                events
                    .into_iter()
                    .filter(|event| event.event == "reopened")
                    .map(|event| event.created_at),
            );
            if len < PAGE {
                break;
            }
        }
        Ok(reopens)
    }

    /// A label write with this connection's group labels (HS2-PQ4A2C): unchanged when the
    /// mapping is off, so a hand-added `hs-group:` label stays an ordinary tag.
    fn with_group_labels(
        &self,
        labels: Vec<String>,
        current: &[String],
        change: Option<&Option<String>>,
    ) -> Vec<String> {
        if !self.config.group_labels {
            return labels;
        }
        let mut labels = crate::group_label::apply(labels, current, change);
        labels.sort();
        labels.dedup();
        labels
    }

    fn api_ticket(&self, issue: GitHubIssue, comments: Vec<GitHubComment>) -> ApiTicket {
        let labels = issue
            .labels
            .iter()
            .map(|label| label.name.clone())
            .collect::<Vec<_>>();
        let category = mapped_label(&labels, "category:").unwrap_or_else(|| "issue".into());
        let priority = mapped_label(&labels, "priority:")
            .as_deref()
            .and_then(parse_priority)
            .unwrap_or_default();
        let status = issue_status(&issue.state, &labels);
        // Attachment link comments this provider wrote project as attachments, not notes.
        let mut attachments = Vec::new();
        let notes = comments
            .into_iter()
            .filter_map(|comment| {
                if let Some((id, marker)) = github_attachments::parse_comment(&comment.body) {
                    attachments.push(github_attachments::api_attachment(
                        id,
                        marker,
                        comment.created_at,
                        attachment_comment_revision(&comment.body),
                    ));
                    return None;
                }
                Some(comment)
            })
            .map(|comment| {
                let (text, confidence) = note_trailer::parse_comment(&comment.body);
                let (feedback_request, response_to) =
                    note_trailer::parse_feedback_metadata(&comment.body);
                ApiNote {
                    id: comment.id.to_string(),
                    hotsheet_note_id: note_trailer::parse_note_id(&comment.body),
                    kind: note_trailer::parse_explicit_kind(&comment.body).unwrap_or_else(|| {
                        hotsheet_model::Note::infer_kind(
                            if feedback_request {
                                NoteKind::FeedbackNeeded
                            } else {
                                NoteKind::Regular
                            },
                            false,
                            &text,
                        )
                    }),
                    kind_explicit: note_trailer::parse_explicit_kind(&comment.body).is_some(),
                    created_at: comment.created_at.clone(),
                    edited_at: comment.updated_at.unwrap_or(comment.created_at),
                    summary: None,
                    confidence,
                    feedback_for: None,
                    feedback_request,
                    response_to,
                    ai_feedback: hotsheet_model::AiFeedback::from_legacy_text(&text),
                    human_edited: false,
                    // HS2-Z3SBRQ: the AI author a Hot Sheet comment records.
                    actor: note_trailer::parse_note_actor(&comment.body),
                    text,
                }
            })
            .collect::<Vec<_>>();
        let latest_confidence = note_trailer::latest_confidence(status, &notes, None);
        let close_reason = if status == Status::Deleted {
            // Trash closes every issue as `not_planned`; only the `closed:` label kept on
            // delete says whether, and how, the ticket was closed before (GH-5).
            close_reason_from_labels(&labels)
        } else if issue.state == "closed" {
            Some(
                close_reason_from_labels(&labels).unwrap_or(match issue.state_reason.as_deref() {
                    Some("not_planned") => CloseReason::NotPlanned,
                    _ => CloseReason::Completed,
                }),
            )
        } else {
            None
        };
        let duplicate_of = if issue.state == "closed" {
            mapped_label(&labels, DUPLICATE_OF_PREFIX)
        } else {
            None
        };
        let native_id = issue.number.to_string();
        let details = strip_transfer_markers(issue.body.as_deref().unwrap_or_default());
        // Same projection as Markdown tickets, details marker included (HS2-NVD36W).
        let feedback_needed = hotsheet_ticketing::wire::api_feedback_needed(&notes, &details);
        let group_labels = self.config.group_labels;
        ApiTicket {
            group: group_labels
                .then(|| crate::group_label::group_of(&labels))
                .flatten(),
            connection_id: self.config.connection_id.clone(),
            native_id: native_id.clone(),
            qualified_id: format!("{}:{native_id}", self.config.connection_id),
            native_url: Some(issue.html_url),
            concurrency_token: Some(issue.updated_at.clone()),
            pending_operation_ids: Vec::new(),
            id: native_id.clone(),
            slug: format!("{}#{native_id}", self.config.repository),
            title: issue.title,
            details,
            category,
            priority,
            status,
            started_phase: None,
            up_next: status.is_active() && labels.iter().any(|label| label == "up-next"),
            feedback_needed,
            needs_review: false,
            tags: labels
                .into_iter()
                .filter(|label| {
                    !is_provider_label(label)
                        && !(group_labels && crate::group_label::is_group_label(label))
                })
                .collect(),
            blocked_by: vec![],
            follow_ups: vec![],
            orchestration_links: Vec::new(),
            follow_up_link_error: None,
            blocked_reason: None,
            created_at: issue.created_at,
            updated_at: issue.updated_at,
            completed_at: issue.closed_at.clone(),
            verified_at: (status == Status::Verified)
                .then(|| issue.closed_at.clone())
                .flatten(),
            closed_at: issue.closed_at,
            close_reason,
            duplicate_of,
            copied_from: None,
            transfer_operation_id: transfer_marker(
                issue.body.as_deref().unwrap_or_default(),
                "operation",
            ),
            transferred_from: transfer_marker(issue.body.as_deref().unwrap_or_default(), "source"),
            moved_to_store: None,
            moved_at: None,
            claimed_by: None,
            claim_lease_expires_at: None,
            claim_eta_at: None,
            claim_started_at: None,
            started_phase_since: None,
            started_phase_estimate_ms: None,
            claim_standing: None,
            worker_label: None,
            claim_origin: None,
            legacy_number: None,
            claim_count: 0,
            claim_history: vec![],
            assignees: issue.assignees.into_iter().map(|user| user.login).collect(),
            review_requests: vec![],
            schema: 1,
            notes,
            latest_confidence,
            attachments,
            warnings: vec![],
            auto_context: vec![],
            created_by: None,
            due_on: None,
            milestone: None,
        }
    }

    /// Reject filters the native page API cannot evaluate (shared by paged reads).
    fn check_query_filters(&self, query: &TicketQuery) -> Result<(), ProviderError> {
        if query.review_requested.is_some()
            || query.review_by.is_some()
            || query.claimed.is_some()
            || query.blocked.is_some()
            || query.page_after.is_some()
            || query.completed_after.is_some()
            || query.min_confidence.is_some()
            || query.max_confidence.is_some()
            || query.completed_before.is_some()
            || query.verified_after.is_some()
            || query.verified_before.is_some()
            || query.has_attachment.is_some()
            || query.has_media_annotation.is_some()
            || !query.attachment_patterns.is_empty()
        {
            return Err(ProviderError::Unsupported {
                connection_id: self.config.connection_id.clone(),
                capability: "requested query filter",
            });
        }
        Ok(())
    }

    fn issue_page(
        &self,
        cursor: Option<&str>,
        updated_after: Option<&str>,
        limit: usize,
        open_up_next: bool,
    ) -> Result<GitHubIssuePage, ProviderError> {
        let mut url = if let Some(cursor) = cursor {
            self.page_cursor(cursor)?
        } else {
            let filter = if open_up_next {
                "state=open&labels=up-next"
            } else {
                "state=all"
            };
            self.endpoint(&format!(
                "issues?{filter}&direction=asc&per_page={}",
                limit.min(100)
            ))
        };
        // HS2-6QJ59C: a UTC bound never carries a `+` the query string would decode as a
        // space; one that cannot be read is left to the exact post-filter.
        if let Some(since) = updated_after.and_then(crate::native_time::utc_lower_bound)
            && cursor.is_none()
        {
            url.push_str("&since=");
            url.push_str(&since);
        }
        let url = crate::github_pagination::target(&self.config.api_base, &url)
            .map_err(|error| self.pagination_error(error))?;
        let response = self.request("GET", &url, None)?;
        let server_time = response
            .headers
            .get("date")
            .and_then(|date| OffsetDateTime::parse(date, &Rfc2822).ok());
        let next = response
            .headers
            .get("link")
            .and_then(|link| next_link(link));
        let issues = self
            .json::<Vec<GitHubIssue>>(response)?
            .into_iter()
            .filter(|issue| issue.pull_request.is_none())
            .collect();
        let next = next.map(|next| self.next_issue_cursor(&next)).transpose()?;
        if next.as_deref() == Some(url.as_str()) {
            return Err(self.pagination_error("GitHub pagination cycle detected"));
        }
        Ok((issues, next, server_time))
    }

    fn pagination_error(&self, message: &str) -> ProviderError {
        ProviderError::Conflict {
            ticket: self.config.connection_id.clone(),
            message: message.into(),
        }
    }

    fn next_issue_cursor(&self, link: &str) -> Result<String, ProviderError> {
        let api_base = &self.config.api_base;
        let link = crate::github_pagination::target(api_base, link)
            .map_err(|error| self.pagination_error(error))?;
        let numeric_prefix = crate::github_pagination::target(
            api_base,
            &format!("{}/repositories/", api_base.trim_end_matches('/')),
        )
        .map_err(|error| self.pagination_error(error))?;
        // HS2-J7GZ4J: GitHub emits numeric aliases in Link headers. Carry the query to
        // our configured collection so its path still controls which repository is read.
        if let Some((path, query)) = link.split_once('?')
            && let Some(repository_id) = path
                .strip_prefix(&numeric_prefix)
                .and_then(|resource| resource.strip_suffix("/issues"))
            && !repository_id.is_empty()
            && repository_id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return self.page_cursor(&self.endpoint(&format!("issues?{query}")));
        }
        self.page_cursor(&link)
    }

    fn page_cursor(&self, cursor: &str) -> Result<String, ProviderError> {
        let cursor = crate::github_pagination::target(&self.config.api_base, cursor)
            .map_err(|error| self.pagination_error(error))?;
        let api_prefix = crate::github_pagination::target(
            &self.config.api_base,
            &format!("{}/", self.config.api_base.trim_end_matches('/')),
        )
        .map_err(|error| self.pagination_error(error))?;
        let issue_resource =
            crate::github_pagination::target(&self.config.api_base, &self.endpoint("issues"))
                .map_err(|error| self.pagination_error(error))?;
        // HS2-TAG2ZP: a query value containing /issues? cannot grant resource scope.
        let is_issue_page = cursor
            .split_once('?')
            .is_some_and(|(path, _)| path == issue_resource);
        if !cursor.starts_with(&api_prefix) || !is_issue_page {
            return Err(self.pagination_error("invalid GitHub page cursor"));
        }
        Ok(cursor)
    }

    fn enter_page_walk(
        &self,
        walk: &mut crate::github_pagination::Walk,
        cursor: Option<&str>,
    ) -> Result<(), ProviderError> {
        let url = match cursor {
            Some(cursor) => self.page_cursor(cursor)?,
            None => self.endpoint("issues?state=all&direction=asc&per_page=100"),
        };
        walk.enter(&url)
            .map_err(|error| self.pagination_error(error))
    }

    /// Drop the cached issue list, so the next read walks GitHub again.
    fn invalidate_issue_list(&self) {
        if let Some(cache) = &self.issues_cache {
            *cache.lock_or_recover() = None;
        }
    }

    fn list_issues(&self, updated_after: Option<&str>) -> Result<Vec<GitHubIssue>, ProviderError> {
        if updated_after.is_none()
            && let Some(cache) = &self.issues_cache
        {
            {
                let mut cached = cache.lock_or_recover();
                if let Some(snapshot) = cached.as_ref()
                    && snapshot.checked_at.elapsed() < ISSUE_LIST_CACHE_TTL
                {
                    return Ok(snapshot.issues.clone());
                }
                // Keep this per-provider lock through the refresh: parallel board columns
                // share one GitHub walk instead of all consuming the remaining API budget.
                if let Some(snapshot) = cached.as_mut()
                    && snapshot.full_scan_at.elapsed() < ISSUE_LIST_FULL_REFRESH_INTERVAL
                    && let Some(since) =
                        incremental_since(snapshot.server_watermark, &snapshot.issues)
                {
                    let (changed, server_time) = self.fetch_issues(Some(&since))?;
                    merge_issue_changes(&mut snapshot.issues, changed);
                    snapshot.checked_at = Instant::now();
                    snapshot.server_watermark = server_time.or(snapshot.server_watermark);
                    return Ok(snapshot.issues.clone());
                }
                let (issues, server_watermark) = self.fetch_issues(None)?;
                let now = Instant::now();
                *cached = Some(IssueSnapshot {
                    checked_at: now,
                    full_scan_at: now,
                    server_watermark,
                    issues: issues.clone(),
                });
                return Ok(issues);
            }
        }
        self.fetch_issues(updated_after).map(|(issues, _)| issues)
    }

    fn fetch_issues(
        &self,
        updated_after: Option<&str>,
    ) -> Result<(Vec<GitHubIssue>, Option<OffsetDateTime>), ProviderError> {
        let mut cursor = None;
        let mut issues = Vec::new();
        let mut server_watermark = None;
        let mut walk = crate::github_pagination::Walk::new(ISSUE_PAGE_REQUEST_LIMIT);
        loop {
            self.enter_page_walk(&mut walk, cursor.as_deref())?;
            let (page, next, server_time) =
                self.issue_page(cursor.as_deref(), updated_after, 100, false)?;
            if cursor.is_none() {
                server_watermark = server_time;
            }
            issues.extend(page);
            let Some(next) = next else { break };
            cursor = Some(next);
        }
        Ok((issues, server_watermark))
    }
}

/// GitHub's `since` is strictly after its timestamp. Re-read the latest second so
/// updates sharing that second with the current high-water mark cannot be missed.
fn incremental_since(
    server_watermark: Option<OffsetDateTime>,
    issues: &[GitHubIssue],
) -> Option<String> {
    let newest = server_watermark.or_else(|| {
        issues
            .iter()
            .map(|issue| Timestamp::new(issue.updated_at.clone()).instant())
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .max()
    })?;
    Some(Timestamp::from_datetime(newest - time::Duration::seconds(1)).to_string())
}

fn merge_issue_changes(issues: &mut Vec<GitHubIssue>, changed: Vec<GitHubIssue>) {
    let mut by_number = issues
        .iter()
        .enumerate()
        .map(|(index, issue)| (issue.number, index))
        .collect::<HashMap<_, _>>();
    for issue in changed {
        if let Some(&index) = by_number.get(&issue.number) {
            issues[index] = issue;
        } else {
            by_number.insert(issue.number, issues.len());
            issues.push(issue);
        }
    }
}

impl TicketProvider for GitHubProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        self.config.descriptor()
    }

    fn query(&self, query: &TicketQuery) -> Result<Vec<ApiTicket>, ProviderError> {
        if query.review_requested.is_some()
            || query.review_by.is_some()
            || query.claimed.is_some()
            || query.blocked.is_some()
            || query.page_after.is_some()
            || query.completed_after.is_some()
            || query.min_confidence.is_some()
            || query.max_confidence.is_some()
            || query.completed_before.is_some()
            || query.verified_after.is_some()
            || query.verified_before.is_some()
            || query.has_attachment.is_some()
            || query.has_media_annotation.is_some()
            || !query.attachment_patterns.is_empty()
        {
            return Err(ProviderError::Unsupported {
                connection_id: self.config.connection_id.clone(),
                capability: "requested query filter",
            });
        }
        let mut tickets = self
            .list_issues(query.updated_after.as_deref())?
            .into_iter()
            .map(|issue| self.api_ticket(issue, vec![]))
            .filter(|ticket| provider_text_matches(ticket, query.text.as_deref()))
            .filter(|ticket| hotsheet_ticketing::provider_group_matches(ticket, query))
            .filter(|ticket| query.status.is_none_or(|status| ticket.status == status))
            .filter(|ticket| {
                query
                    .collection
                    .is_none_or(|collection| collection.matches_status(ticket.status))
            })
            .filter(|ticket| !query.up_next_only || ticket.up_next)
            .filter(|ticket| {
                query
                    .priority
                    .is_none_or(|priority| ticket.priority == priority)
            })
            .filter(|ticket| query.tags.iter().all(|tag| ticket.tags.contains(tag)))
            .filter(|ticket| {
                query
                    .category
                    .as_deref()
                    .is_none_or(|category| ticket.category == category)
            })
            .filter(|ticket| {
                if query.open_only {
                    ticket.close_reason.is_none()
                } else {
                    true
                }
            })
            .filter(|ticket| {
                query
                    .close_reason
                    .is_none_or(|reason| ticket.close_reason == Some(reason))
            })
            .filter(|ticket| {
                query
                    .closed
                    .is_none_or(|closed| ticket.close_reason.is_some() == closed)
            })
            .filter(|ticket| {
                query
                    .assignee
                    .as_deref()
                    .is_none_or(|assignee| ticket.assignees.iter().any(|value| value == assignee))
            })
            .filter(|ticket| {
                query.created_after.as_deref().is_none_or(|after| {
                    hotsheet_ticketing::timestamp_in_range(&ticket.created_at, Some(after), None)
                }) && query.created_before.as_deref().is_none_or(|before| {
                    hotsheet_ticketing::timestamp_in_range(&ticket.created_at, None, Some(before))
                }) && query.updated_after.as_deref().is_none_or(|after| {
                    hotsheet_ticketing::timestamp_in_range(&ticket.updated_at, Some(after), None)
                }) && query.updated_before.as_deref().is_none_or(|before| {
                    hotsheet_ticketing::timestamp_in_range(&ticket.updated_at, None, Some(before))
                })
            })
            .collect::<Vec<_>>();
        tickets.sort_by(|left, right| {
            compare_provider_tickets(left, right, query.sort, query.descending)
        });
        if let Some(limit) = query.limit {
            tickets.truncate(limit);
        }
        Ok(tickets)
    }

    fn query_page(
        &self,
        query: &TicketQuery,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ProviderTicketPage, ProviderError> {
        self.check_query_filters(query)?;
        if query.descending || !matches!(query.sort, SortKey::Id | SortKey::Created) {
            let mut unbounded = query.clone();
            unbounded.limit = None;
            unbounded.page_after = None;
            let rows = self.query(&unbounded)?;
            let offset =
                cursor
                    .unwrap_or("0")
                    .parse::<usize>()
                    .map_err(|_| ProviderError::Conflict {
                        ticket: self.config.connection_id.clone(),
                        message: "invalid provider page cursor".into(),
                    })?;
            let end = offset.saturating_add(limit).min(rows.len());
            return Ok(ProviderTicketPage {
                items: rows[offset.min(rows.len())..end].to_vec(),
                next_cursor: (end < rows.len()).then(|| end.to_string()),
            });
        }
        let (issues, next_cursor, _) = self.issue_page(
            cursor,
            query.updated_after.as_deref(),
            limit,
            query.open_only && query.up_next_only,
        )?;
        Ok(ProviderTicketPage {
            items: filter_provider_ticket_page(
                issues
                    .into_iter()
                    .map(|issue| self.api_ticket(issue, vec![]))
                    .collect(),
                query,
            ),
            next_cursor,
        })
    }

    /// Value keyset (HS2-74H84S). Only ascending creation order is natively keyset-safe:
    /// GitHub orders issue numbers numerically while the checkout `id` order compares
    /// native ids as strings, so every other sort resumes over the full filtered result.
    fn query_after(
        &self,
        query: &TicketQuery,
        after: Option<&MergeKey>,
        resume: Option<&str>,
        limit: usize,
    ) -> Result<ProviderKeysetPage, ProviderError> {
        if query.descending || query.sort != SortKey::Created {
            return Ok(keyset_page_from_rows(
                self.query(&unbounded_query(query))?,
                query,
                after,
                limit,
            ));
        }
        self.check_query_filters(query)?;
        let mut walk = crate::github_pagination::Walk::new(ISSUE_PAGE_REQUEST_LIMIT);
        let mut restart_allowed = resume.is_some();
        keyset_page_from_native_pages(query, after, resume, limit, |cursor| {
            // An obsolete resume hint legitimately falls back to a new walk at page one.
            if cursor.is_none() && restart_allowed {
                walk = crate::github_pagination::Walk::new(ISSUE_PAGE_REQUEST_LIMIT);
                restart_allowed = false;
            }
            self.enter_page_walk(&mut walk, cursor)?;
            let (issues, next, _) = self.issue_page(
                cursor,
                query.updated_after.as_deref(),
                NATIVE_KEYSET_PAGE,
                false,
            )?;
            Ok((
                issues
                    .into_iter()
                    .map(|issue| self.api_ticket(issue, vec![]))
                    .collect(),
                next,
            ))
        })
    }

    fn summary(
        &self,
        now: &str,
        day_starts: &[String],
    ) -> Result<ProviderTicketSummary, ProviderError> {
        let mut summary = ProviderTicketSummary::default();
        for issue in self.list_issues(None)? {
            summary.add_ticket(&self.api_ticket(issue, vec![]), now, day_starts);
        }
        Ok(summary)
    }

    fn find_transfer(&self, operation_id: &str) -> Result<Option<ApiTicket>, ProviderError> {
        // HS2-CCCC4S: always a fresh walk, never the cached list: a retry must see an issue a
        // create made even when that create's answer was lost.
        Ok(self
            .fetch_issues(None)?
            .0
            .into_iter()
            .find(|issue| {
                transfer_marker(issue.body.as_deref().unwrap_or_default(), "operation").as_deref()
                    == Some(operation_id)
            })
            .map(|issue| self.api_ticket(issue, vec![])))
    }

    fn group_directory(&self) -> Result<hotsheet_ticketing::groups::GroupDirectory, ProviderError> {
        if !self.config.group_labels {
            return self.unsupported("groups");
        }
        // One fresh walk over every issue, Trash included: no label filter selects a prefix.
        Ok(crate::group_label::directory(
            self.fetch_issues(None)?
                .0
                .into_iter()
                .map(|issue| self.api_ticket(issue, vec![])),
        ))
    }

    fn set_group_of_members(
        &self,
        directory: &hotsheet_ticketing::groups::GroupDirectory,
        from_key: &str,
        to: Option<&str>,
        _message: &str,
    ) -> Result<hotsheet_ticketing::groups::GroupWrite, ProviderError> {
        if !self.config.group_labels {
            return self.unsupported("groups");
        }
        crate::group_label::set_group_of_members(self, directory, from_key, to, |native_id| {
            let ticket = self.api_ticket(self.issue(native_id)?, vec![]);
            Ok((ticket.group, ticket.concurrency_token, ticket.status))
        })
    }

    fn get(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        let mut ticket = self.api_ticket(self.issue(native_id)?, self.comments(native_id)?);
        if let Some(assets) = &self.config.attachments {
            let ids = ticket
                .attachments
                .iter()
                .map(|attachment| attachment.id.clone())
                .collect::<Vec<_>>();
            let manifests = self.attachment_manifests_for_detail(assets, &ids)?;
            for (attachment, manifest) in ticket.attachments.iter_mut().zip(manifests) {
                if let Some(manifest) = manifest {
                    let marker = self.manifest_marker(assets, &attachment.id, &manifest)?;
                    attachment.crop = marker.crop;
                    attachment.annotations = marker.annotations;
                    attachment.revision = Some(attachment_comment_revision(&manifest.body));
                }
            }
        }
        if note_trailer::needs_reopen_history(ticket.status, &ticket.notes) {
            let reopens = self.reopen_times(native_id)?;
            ticket.latest_confidence = note_trailer::latest_confidence(
                ticket.status,
                &ticket.notes,
                note_trailer::last_reopen(reopens.iter().map(String::as_str)),
            );
        }
        Ok(ticket)
    }

    fn create(
        &self,
        _ctx: MutationContext,
        draft: ProviderDraft,
    ) -> Result<ApiTicket, ProviderError> {
        let group = crate::group_label::check_change(
            &self.config.connection_id,
            self.config.group_labels,
            draft.group.map(Some),
        )?;
        // HS2-A820C1: milestone links and ticket due dates come with HS2-6BKPP6; until
        // then the write is refused before any request, never dropped.
        if draft.milestone.is_some() {
            return self.unsupported("milestones");
        }
        if draft.due_on.is_some() {
            return self.unsupported("due_dates");
        }
        if !draft.blocked_by.is_empty() {
            return Err(ProviderError::Unsupported {
                connection_id: self.config.connection_id.clone(),
                capability: "dependencies",
            });
        }
        if let Some(transfer) = &draft.transfer
            && let Some(existing) = self.find_transfer(&transfer.operation_id)?
        {
            if existing.transferred_from.as_deref() == Some(&transfer.source.qualified()) {
                return Ok(existing);
            }
            return Err(ProviderError::Conflict {
                ticket: transfer.operation_id.clone(),
                message: "operation id belongs to another source".into(),
            });
        }
        let mut body = draft.details;
        if let Some(transfer) = draft.transfer {
            body.push_str(&format!(
                "\n\n<!-- hotsheet-transfer {} -->",
                json!({"operation":transfer.operation_id,"source":transfer.source.qualified()})
            ));
        }
        let labels = mapped_labels(
            &draft.category,
            draft.priority,
            &draft.tags,
            Some(draft.status),
            draft.up_next,
            None,
            None,
        );
        let labels = self.with_group_labels(labels, &[], group.as_ref());
        let response = self.request(
            "POST",
            &self.endpoint("issues"),
            Some(&json!({"title":draft.title,"body":body,"labels":labels})),
        )?;
        let issue: GitHubIssue = self.json(response)?;
        Ok(self.api_ticket(issue, vec![]))
    }

    fn update(
        &self,
        native_id: &str,
        now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<ApiTicket, ProviderError> {
        self.update_timed(native_id, now, patch)
            .map(|(ticket, _)| ticket)
    }

    fn update_timed(
        &self,
        native_id: &str,
        _now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<(ApiTicket, ProviderMutationTiming), ProviderError> {
        let mut timing = ProviderMutationTiming::default();
        validate_number(native_id)?;
        // HS2-PQ4A2C: groups ride on `hs-group:<id>` labels when the connection turns them
        // on; otherwise a group write is refused, never dropped silently (HS2-PDSHNN).
        let group = crate::group_label::check_change(
            &self.config.connection_id,
            self.config.group_labels,
            patch.group,
        )?;
        // HS2-A820C1: milestone links and ticket due dates come with HS2-6BKPP6; until
        // then the write is refused before any request, never dropped.
        if patch.milestone.is_some() {
            return self.unsupported("milestones");
        }
        if patch.due_on.is_some() {
            return self.unsupported("due_dates");
        }
        if patch.blocked_reason.is_some() {
            return self.unsupported("blocked_reason");
        }
        if patch.started_phase.is_some() {
            return self.unsupported("started_phase");
        }
        if patch.blocked_by.as_ref().is_some_and(|v| !v.is_empty()) {
            return Err(ProviderError::Unsupported {
                connection_id: self.config.connection_id.clone(),
                capability: "dependencies",
            });
        }
        let read_started = Instant::now();
        let current = self.issue(native_id)?;
        timing.remote_read = read_started.elapsed();
        let token_started = Instant::now();
        if patch
            .expected_token
            .as_deref()
            .is_some_and(|token| token != current.updated_at)
        {
            return Err(ProviderError::Conflict {
                ticket: format!("{}:{native_id}", self.config.connection_id),
                message: hotsheet_ticketing::provider::ISSUE_CHANGED_SINCE_READ.into(),
            });
        }
        timing.token_check = token_started.elapsed();
        let current_ticket = self.api_ticket(current.clone(), vec![]);
        let category = patch.category.unwrap_or(current_ticket.category);
        let priority = patch.priority.unwrap_or(current_ticket.priority);
        let tags = patch.tags.unwrap_or(current_ticket.tags);
        let status = patch.status.unwrap_or(current_ticket.status);
        let up_next = patch.up_next.unwrap_or(current_ticket.up_next);
        // A closed issue keeps the outcome it was closed with (HS2-K8R3T8): GitHub resets
        // `state_reason` to `completed` on any PATCH that omits it, so every closed write
        // re-sends the current reason and its `closed:` / `duplicate-of:` labels. Reopening
        // drops them so a later close starts clean.
        let closed = closes_issue(status);
        let close_reason = closed.then(|| {
            current_ticket
                .close_reason
                .unwrap_or(CloseReason::Completed)
        });
        let duplicate_of = if closed {
            current_ticket.duplicate_of.clone()
        } else {
            None
        };
        let current_labels = label_names(&current);
        let labels = if status == Status::Deleted {
            // Delete moves the issue to Trash and keeps what Restore needs (GH-5).
            let previous = if current_ticket.status == Status::Deleted {
                trash::deleted_from(&current_labels)
            } else {
                Some(current_ticket.status)
            };
            trash::trashed_labels(
                &category,
                priority,
                &tags,
                previous,
                current_ticket.close_reason,
                duplicate_of.as_deref(),
            )
        } else {
            mapped_labels(
                &category,
                priority,
                &tags,
                Some(status),
                up_next,
                close_reason,
                duplicate_of.as_deref(),
            )
        };
        // Trash keeps the group label too, so Restore returns the ticket to its group.
        let labels = self.with_group_labels(labels, &current_labels, group.as_ref());
        let mut body = patch
            .details
            .unwrap_or_else(|| current.body.clone().unwrap_or_default());
        if let Some(marker) = transfer_suffix(current.body.as_deref().unwrap_or_default())
            && !body.contains("<!-- hotsheet-transfer ")
        {
            body.push_str(&marker);
        }
        let mut payload = json!({
            "title": patch.title.unwrap_or(current.title),
            "body": body,
            "state": if closed { "closed" } else { "open" },
            "labels": labels,
        });
        if status == Status::Deleted {
            payload["state_reason"] = json!(trash::TRASH_STATE_REASON);
        } else if let Some(reason) = close_reason {
            payload["state_reason"] = json!(github_state_reason(reason));
        }
        let write_started = Instant::now();
        let response = self.request(
            "PATCH",
            &self.endpoint(&format!("issues/{native_id}")),
            Some(&payload),
        )?;
        timing.remote_write = write_started.elapsed();
        let ack_started = Instant::now();
        let issue: GitHubIssue = self.json(response)?;
        let ticket = self.api_ticket(issue, vec![]);
        timing.acknowledgement = ack_started.elapsed();
        Ok((ticket, timing))
    }

    fn add_note(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        self.add_note_with_metadata(native_id, ctx, kind, NoteMetadataInput::default(), text)
    }

    /// The confidence rides on a `Confidence: NN%` comment trailer (HS2-5YNASC).
    fn add_note_with_metadata(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        metadata: NoteMetadataInput,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        let marker = note_trailer::note_marker(ctx.generated_id);
        if self
            .comments(native_id)?
            .iter()
            .any(|comment| comment.body.contains(&marker))
        {
            return self.get(native_id);
        }
        let kind = hotsheet_model::Note::infer_kind(kind, metadata.kind_explicit, &text);
        if let Some(request_id) = metadata.response_to.as_deref() {
            let ticket = self.get(native_id)?;
            if kind != NoteKind::Regular
                || !ticket
                    .notes
                    .iter()
                    .any(|note| note.id == request_id && note.kind == NoteKind::FeedbackNeeded)
            {
                return Err(ProviderError::Conflict {
                    ticket: native_id.into(),
                    message: hotsheet_ticketing::provider::INVALID_NOTE_RESPONSE_TARGET.into(),
                });
            }
        }
        let mut body = note_trailer::compose_explicit_feedback_comment(
            &text,
            metadata.confidence,
            ctx.generated_id,
            kind,
            metadata.response_to.as_deref(),
            metadata.kind_explicit,
        );
        // HS2-Z3SBRQ: the AI that wrote it, so an answer can be routed back to it.
        note_trailer::append_note_actor(&mut body, metadata.actor.as_ref());
        self.request(
            "POST",
            &self.endpoint(&format!("issues/{native_id}/comments")),
            Some(&json!({ "body": body })),
        )?;
        self.get(native_id)
    }

    /// Upload to the assets repository, then link it from one marked issue comment
    /// (HS2-HSA64D). The marker makes a retry return the existing attachment.
    fn add_attachment(
        &self,
        native_id: &str,
        attachment: ApiAttachment,
        bytes: Vec<u8>,
    ) -> Result<ApiTicket, ProviderError> {
        validate_number(native_id)?;
        let Some(assets) = self.config.attachments.clone() else {
            return self.unsupported("attachments");
        };
        if !github_attachments::valid_attachment_id(&attachment.id) {
            return Err(ProviderError::InvalidNativeId {
                provider: "github",
                id: attachment.id,
            });
        }
        let key = github_attachments::marker_key(&attachment.id);
        if self
            .comments(native_id)?
            .iter()
            .any(|comment| comment.body.contains(&key))
        {
            return self.get(native_id);
        }
        let path = assets.file_path(&attachment.id, &attachment.filename);
        let file = self.upload_asset(&assets, &path, &attachment.filename, native_id, &bytes)?;
        let url = assets.link_url(&self.config.api_base, &file.path, file.html_url.as_deref());
        let marker = AttachmentMarker {
            filename: attachment.filename,
            path: file.path,
            repository: assets.repository,
            branch: assets.branch,
            sha: Some(file.sha),
            rendition_sha: None,
            rendition_path: None,
            crop: None,
            annotations: vec![],
            batch_id: attachment.batch_id,
            batch_label: attachment.batch_label,
            actor: attachment.actor,
            purpose: attachment.purpose,
        };
        let body = github_attachments::compose_comment(&attachment.id, &url, &marker);
        self.request(
            "POST",
            &self.endpoint(&format!("issues/{native_id}/comments")),
            Some(&json!({ "body": body })),
        )?;
        self.get(native_id)
    }

    /// Read an attachment's bytes through the authenticated API, so private assets
    /// repositories render without exposing a token to the browser.
    fn attachment_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        validate_number(native_id)?;
        let (_, mut marker) = self.attachment_marker_comment(native_id, attachment_id)?;
        if let Some(assets) = &self.config.attachments
            && let Some((manifest, _)) = self.attachment_manifest(assets, attachment_id)?
        {
            marker = self.manifest_marker(assets, attachment_id, &manifest)?;
        }
        self.asset_bytes(
            &marker,
            marker.rendition_sha.as_deref().or(marker.sha.as_deref()),
        )
    }

    fn attachment_original_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        validate_number(native_id)?;
        let (_, marker) = self.attachment_marker_comment(native_id, attachment_id)?;
        self.asset_bytes(&marker, marker.sha.as_deref())
    }

    fn set_attachment_markup(
        &self,
        native_id: &str,
        attachment_id: &str,
        expected_revision: Option<&str>,
        markup: hotsheet_ticketing::store::AttachmentMarkup,
    ) -> Result<ApiTicket, ProviderError> {
        self.update_attachment_markup(native_id, attachment_id, expected_revision, markup)
    }

    fn close(
        &self,
        native_id: &str,
        _now: Timestamp,
        reason: CloseReason,
        duplicate_of: Option<String>,
    ) -> Result<ApiTicket, ProviderError> {
        // GitHub only records `completed` / `not_planned`; the exact Hot Sheet reason and the
        // duplicate target ride on provider-owned labels so they survive a round trip
        // (HS2-K8R3T8). The current labels are read first so ordinary tags are kept.
        let issue = self.issue(native_id)?;
        let current_labels = label_names(&issue);
        let current = self.api_ticket(issue, vec![]);
        let labels = mapped_labels(
            &current.category,
            current.priority,
            &current.tags,
            Some(Status::Completed),
            false,
            Some(reason),
            duplicate_of.as_deref(),
        );
        let labels = self.with_group_labels(labels, &current_labels, None);
        let response = self.request(
            "PATCH",
            &self.endpoint(&format!("issues/{native_id}")),
            Some(&json!({
                "state": "closed",
                "state_reason": github_state_reason(reason),
                "labels": labels,
            })),
        )?;
        let issue: GitHubIssue = self.json(response)?;
        Ok(self.api_ticket(issue, vec![]))
    }

    fn assign(
        &self,
        native_id: &str,
        _now: Timestamp,
        assignees: Option<Vec<String>>,
        reviews: Vec<ReviewRequest>,
    ) -> Result<ApiTicket, ProviderError> {
        if !reviews.is_empty() {
            return Err(ProviderError::Unsupported {
                connection_id: self.config.connection_id.clone(),
                capability: "review_requests",
            });
        }
        let response = self.request(
            "PATCH",
            &self.endpoint(&format!("issues/{native_id}")),
            Some(&json!({"assignees":assignees.unwrap_or_default()})),
        )?;
        let issue: GitHubIssue = self.json(response)?;
        Ok(self.api_ticket(issue, vec![]))
    }

    fn restore(&self, native_id: &str, _now: Timestamp) -> Result<ApiTicket, ProviderError> {
        self.restore_from_trash(native_id)
    }

    fn purge_trashed(
        &self,
        native_id: &str,
    ) -> Result<hotsheet_ticketing::ProviderPurgeOutcome, ProviderError> {
        self.delete_trashed_issue(native_id)
    }

    fn assign_current_user(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        validate_number(native_id)?;
        let response = self.request(
            "GET",
            &format!("{}/user", self.config.api_base.trim_end_matches('/')),
            None,
        )?;
        let user: Value = self.json(response)?;
        let login = user
            .get("login")
            .and_then(Value::as_str)
            .filter(|login| !login.is_empty())
            .ok_or_else(|| ProviderError::Conflict {
                ticket: format!("{}:{native_id}", self.config.connection_id),
                message: "GitHub credential user response has no login".into(),
            })?;
        let response = self.request(
            "POST",
            &self.endpoint(&format!("issues/{native_id}/assignees")),
            Some(&json!({"assignees":[login]})),
        )?;
        let issue: GitHubIssue = self.json(response)?;
        Ok(self.api_ticket(issue, vec![]))
    }

    fn claim_next(
        &self,
        _: Timestamp,
        _: Timestamp,
        _: &str,
        _: Option<String>,
    ) -> Result<Option<ApiTicket>, ProviderError> {
        self.unsupported("claims")
    }
    fn release(&self, _: &str, _: Timestamp, _: &str, _: bool) -> Result<ApiTicket, ProviderError> {
        self.unsupported("claims")
    }
    fn renew(
        &self,
        _: &str,
        _: Timestamp,
        _: Timestamp,
        _: &str,
    ) -> Result<ApiTicket, ProviderError> {
        self.unsupported("claims")
    }
}

impl GitHubProvider {
    fn attachment_marker_comment(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<(GitHubComment, AttachmentMarker), ProviderError> {
        self.comments(native_id)?
            .into_iter()
            .find_map(|comment| {
                github_attachments::parse_comment(&comment.body)
                    .filter(|(id, _)| id == attachment_id)
                    .map(|(_, marker)| (comment, marker))
            })
            .ok_or_else(|| ProviderError::NotFound {
                connection_id: self.config.connection_id.clone(),
                native_id: attachment_id.into(),
            })
    }

    fn asset_bytes(
        &self,
        marker: &AttachmentMarker,
        sha: Option<&str>,
    ) -> Result<Vec<u8>, ProviderError> {
        let encoded = match sha {
            Some(sha) => {
                let blob: GitHubBlob = self.json(self.request(
                    "GET",
                    &self.repository_endpoint(&marker.repository, &format!("git/blobs/{sha}")),
                    None,
                )?)?;
                blob.content
            }
            None => {
                let file: GitHubContentFile = self.json(self.request(
                    "GET",
                    &self.repository_endpoint(
                        &marker.repository,
                        &format!(
                            "contents/{}?ref={}",
                            github_attachments::encode_path(&marker.path),
                            github_attachments::encode_path(&marker.branch)
                        ),
                    ),
                    None,
                )?)?;
                file.content.unwrap_or_default()
            }
        };
        let compact: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
        BASE64
            .decode(compact)
            .map_err(|error| ProviderError::Conflict {
                ticket: self.config.connection_id.clone(),
                message: format!("invalid attachment content from GitHub: {error}"),
            })
    }

    fn attachment_manifest(
        &self,
        assets: &GitHubAttachmentRepository,
        attachment_id: &str,
    ) -> Result<Option<(AttachmentRevisionManifest, String)>, ProviderError> {
        let path = assets.marker_manifest_path(attachment_id);
        let url = self.repository_endpoint(
            &assets.repository,
            &format!(
                "contents/{}?ref={}",
                github_attachments::encode_path(&path),
                github_attachments::encode_path(&assets.branch)
            ),
        );
        let response = match self.request("GET", &url, None) {
            Ok(response) => response,
            Err(ProviderError::NotFound { .. }) => return Ok(None),
            Err(error) => return Err(asset_repository_access_error(error, &assets.repository)),
        };
        let file: GitHubContentFile = self.json(response)?;
        let content = file.content.ok_or_else(|| ProviderError::Conflict {
            ticket: attachment_id.into(),
            message: "GitHub omitted the attachment revision manifest content".into(),
        })?;
        let compact: String = content.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = BASE64
            .decode(compact)
            .map_err(|error| ProviderError::Conflict {
                ticket: attachment_id.into(),
                message: format!("invalid attachment revision manifest encoding: {error}"),
            })?;
        let manifest = serde_json::from_slice(&bytes).map_err(|error| ProviderError::Conflict {
            ticket: attachment_id.into(),
            message: format!("invalid attachment revision manifest: {error}"),
        })?;
        Ok(Some((manifest, file.sha)))
    }

    fn attachment_manifests_for_detail(
        &self,
        assets: &GitHubAttachmentRepository,
        ids: &[String],
    ) -> Result<Vec<Option<AttachmentRevisionManifest>>, ProviderError> {
        const CHUNK: usize = 25;
        let mut manifests = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(CHUNK) {
            if self.transport.supports_manifest_batching()
                && let Some(batch) = self.graphql_attachment_manifests(assets, chunk)?
            {
                manifests.extend(batch);
            } else {
                for id in chunk {
                    manifests.push(self.attachment_manifest(assets, id)?.map(|(body, _)| body));
                }
            }
        }
        Ok(manifests)
    }

    /// GitHub's GraphQL endpoint; GitHub Enterprise serves it beside `/api/v3`.
    fn graphql_endpoint(&self) -> String {
        let base = self.config.api_base.trim_end_matches('/');
        if let Some(root) = base.strip_suffix("/api/v3") {
            format!("{root}/api/graphql")
        } else {
            format!("{base}/graphql")
        }
    }

    /// `None` means the GraphQL response cannot prove which manifests are absent. The caller
    /// then uses the existing REST path for the entire chunk, including partial responses.
    fn graphql_attachment_manifests(
        &self,
        assets: &GitHubAttachmentRepository,
        ids: &[String],
    ) -> Result<Option<Vec<Option<AttachmentRevisionManifest>>>, ProviderError> {
        let (owner, name) = assets
            .repository
            .split_once('/')
            .expect("validated assets repository");
        let mut query = format!(
            "query {{ repository(owner: {}, name: {}) {{",
            serde_json::to_string(owner).expect("owner serializes"),
            serde_json::to_string(name).expect("name serializes")
        );
        for (index, id) in ids.iter().enumerate() {
            let expression = format!("{}:{}", assets.branch, assets.marker_manifest_path(id));
            query.push_str(&format!(
                " m{index}: object(expression: {}) {{ ... on Blob {{ text isTruncated }} }}",
                serde_json::to_string(&expression).expect("expression serializes")
            ));
        }
        query.push_str(" } }");
        let endpoint = self.graphql_endpoint();
        let response = match self.request("POST", &endpoint, Some(&json!({"query": query}))) {
            Ok(response) => response,
            Err(_) => return Ok(None),
        };
        let Ok(value) = serde_json::from_str::<Value>(&response.body) else {
            return Ok(None);
        };
        if value.get("errors").is_some() {
            return Ok(None);
        }
        let Some(repository) = value.pointer("/data/repository").and_then(Value::as_object) else {
            return Ok(None);
        };
        let mut manifests = Vec::with_capacity(ids.len());
        for (index, id) in ids.iter().enumerate() {
            let Some(object) = repository.get(&format!("m{index}")) else {
                return Ok(None);
            };
            if object.is_null() {
                manifests.push(None);
                continue;
            }
            let Some(text) = object.get("text").and_then(Value::as_str) else {
                return Ok(None);
            };
            if object.get("isTruncated") != Some(&Value::Bool(false)) {
                return Ok(None);
            }
            let manifest = serde_json::from_str(text).map_err(|error| ProviderError::Conflict {
                ticket: id.clone(),
                message: format!("invalid attachment revision manifest: {error}"),
            })?;
            manifests.push(Some(manifest));
        }
        Ok(Some(manifests))
    }

    fn manifest_marker(
        &self,
        assets: &GitHubAttachmentRepository,
        attachment_id: &str,
        manifest: &AttachmentRevisionManifest,
    ) -> Result<AttachmentMarker, ProviderError> {
        let (id, marker) = github_attachments::parse_comment(&manifest.body).ok_or_else(|| {
            ProviderError::Conflict {
                ticket: attachment_id.into(),
                message: "attachment revision manifest has an invalid comment".into(),
            }
        })?;
        if id != attachment_id
            || marker.repository != assets.repository
            || marker.branch != assets.branch
        {
            return Err(ProviderError::Conflict {
                ticket: attachment_id.into(),
                message: "attachment revision manifest identity does not match".into(),
            });
        }
        Ok(marker)
    }

    fn write_attachment_manifest(
        &self,
        assets: &GitHubAttachmentRepository,
        attachment_id: &str,
        previous_sha: Option<&str>,
        manifest: &AttachmentRevisionManifest,
    ) -> Result<(), ProviderError> {
        let path = assets.marker_manifest_path(attachment_id);
        let url = self.repository_endpoint(
            &assets.repository,
            &format!("contents/{}", github_attachments::encode_path(&path)),
        );
        let mut body = json!({
            "message": format!("Update attachment markup: {}#{attachment_id}", self.config.repository),
            "content": BASE64.encode(serde_json::to_vec(manifest).expect("manifest serializes")),
            "branch": assets.branch,
        });
        if let Some(sha) = previous_sha {
            body["sha"] = sha.into();
        }
        self.request("PUT", &url, Some(&body)).map_err(
            |error| match asset_repository_access_error(error, &assets.repository) {
                ProviderError::Conflict { .. } => ProviderError::Conflict {
                    ticket: format!("{}:{attachment_id}", self.config.connection_id),
                    message: crate::attachment_crop::CHANGED_DURING_CROP.into(),
                },
                other => other,
            },
        )?;
        Ok(())
    }

    fn update_attachment_markup(
        &self,
        native_id: &str,
        attachment_id: &str,
        expected_revision: Option<&str>,
        markup: hotsheet_ticketing::store::AttachmentMarkup,
    ) -> Result<ApiTicket, ProviderError> {
        validate_number(native_id)?;
        let Some(assets) = self.config.attachments.as_ref() else {
            return self.unsupported("attachment_crop");
        };
        hotsheet_model::validate_media_annotations(&markup.annotations).map_err(|error| {
            ProviderError::Conflict {
                ticket: format!("{}:{native_id}", self.config.connection_id),
                message: error.to_string(),
            }
        })?;
        let (mut comment, mut marker) = self.attachment_marker_comment(native_id, attachment_id)?;
        if marker.repository != assets.repository || marker.branch != assets.branch {
            return Err(ProviderError::Conflict {
                ticket: format!("{}:{native_id}", self.config.connection_id),
                message: "attachment asset repository changed; reconnect the original repository before editing markup".into(),
            });
        }
        let manifest = self.attachment_manifest(assets, attachment_id)?;
        if let Some((saved, _)) = &manifest
            && comment.body != saved.body
        {
            if attachment_comment_revision(&comment.body) != saved.base_comment_revision {
                return Err(ProviderError::Conflict {
                    ticket: format!("{}:{native_id}", self.config.connection_id),
                    message: "attachment comment changed outside the revision manifest".into(),
                });
            }
            let saved_marker = self.manifest_marker(assets, attachment_id, saved)?;
            self.request(
                "PATCH",
                &self.endpoint(&format!("issues/comments/{}", comment.id)),
                Some(&json!({ "body": saved.body })),
            )?;
            comment.body = saved.body.clone();
            marker = saved_marker;
        }
        let current_revision = attachment_comment_revision(&comment.body);
        if expected_revision != Some(current_revision.as_str()) {
            if marker.crop == markup.crop && marker.annotations == markup.annotations {
                return self.get(native_id);
            }
            return Err(ProviderError::Conflict {
                ticket: format!("{}:{native_id}", self.config.connection_id),
                message: crate::attachment_crop::STALE_MARKUP.into(),
            });
        }
        if marker.crop == markup.crop && marker.annotations == markup.annotations {
            return self.get(native_id);
        }
        if marker.crop != markup.crop
            || (markup.crop.is_some()
                && (marker.rendition_sha.is_none() || marker.rendition_path.is_none()))
        {
            if let Some(crop) = markup.crop {
                let original = self.asset_bytes(&marker, marker.sha.as_deref())?;
                let dimensions = hotsheet_ticketing::image_crop::original_dimensions(
                    &marker.filename,
                    &original,
                )
                .map_err(|error| ProviderError::Conflict {
                    ticket: format!("{}:{native_id}", self.config.connection_id),
                    message: error.to_string(),
                })?;
                let normalized = hotsheet_ticketing::image_crop::normalize_crop(crop, dimensions)
                    .map_err(|error| ProviderError::Conflict {
                    ticket: format!("{}:{native_id}", self.config.connection_id),
                    message: error.to_string(),
                })?;
                marker.crop = normalized;
                if let Some(crop) = normalized {
                    let rendition = hotsheet_ticketing::image_crop::cropped_rendition(
                        &marker.filename,
                        &original,
                        crop,
                    )
                    .map_err(|error| ProviderError::Conflict {
                        ticket: format!("{}:{native_id}", self.config.connection_id),
                        message: error.to_string(),
                    })?;
                    let hash = format!("{:x}", Sha256::digest(&rendition));
                    let extension = marker.filename.rsplit('.').next().unwrap_or("png");
                    let filename = format!("crop-{}.{}", &hash[..20], extension);
                    let path = assets.file_path(attachment_id, &filename);
                    let file =
                        self.upload_asset(assets, &path, &filename, native_id, &rendition)?;
                    marker.rendition_sha = Some(file.sha);
                    marker.rendition_path = Some(file.path);
                }
            } else {
                marker.crop = None;
            }
        }
        if marker.crop.is_none() {
            marker.rendition_sha = None;
            marker.rendition_path = None;
        }
        marker.annotations = markup.annotations;
        let (latest, _) = self.attachment_marker_comment(native_id, attachment_id)?;
        if attachment_comment_revision(&latest.body) != current_revision {
            return Err(ProviderError::Conflict {
                ticket: format!("{}:{native_id}", self.config.connection_id),
                message: crate::attachment_crop::CHANGED_DURING_CROP.into(),
            });
        }
        let path = marker.rendition_path.as_deref().unwrap_or(&marker.path);
        let url = assets.link_url(&self.config.api_base, path, None);
        let body = github_attachments::compose_comment(attachment_id, &url, &marker);
        self.write_attachment_manifest(
            assets,
            attachment_id,
            manifest.as_ref().map(|(_, sha)| sha.as_str()),
            &AttachmentRevisionManifest {
                base_comment_revision: current_revision,
                body: body.clone(),
            },
        )?;
        self.request(
            "PATCH",
            &self.endpoint(&format!("issues/comments/{}", comment.id)),
            Some(&json!({ "body": body })),
        )?;
        self.get(native_id)
    }

    /// Commit one attachment file to the assets repository. A path that already exists
    /// (a retry after the upload succeeded but the link comment failed) is reused.
    fn upload_asset(
        &self,
        assets: &GitHubAttachmentRepository,
        path: &str,
        filename: &str,
        native_id: &str,
        bytes: &[u8],
    ) -> Result<GitHubContentFile, ProviderError> {
        let url = self.repository_endpoint(
            &assets.repository,
            &format!("contents/{}", github_attachments::encode_path(path)),
        );
        let body = json!({
            "message": format!(
                "Upload attachment: {filename} ({}#{native_id})",
                self.config.repository
            ),
            "content": BASE64.encode(bytes),
            "branch": assets.branch,
        });
        match self
            .request("PUT", &url, Some(&body))
            .map_err(|error| asset_repository_access_error(error, &assets.repository))
        {
            Ok(response) => {
                let written: GitHubContentWrite = self.json(response)?;
                Ok(written.content)
            }
            Err(error @ ProviderError::Conflict { .. }) => {
                let existing = self.request(
                    "GET",
                    &format!(
                        "{url}?ref={}",
                        github_attachments::encode_path(&assets.branch)
                    ),
                    None,
                );
                match existing {
                    Ok(response) => self.json(response),
                    Err(_) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    fn unsupported<T>(&self, capability: &'static str) -> Result<T, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.config.connection_id.clone(),
            capability,
        })
    }
}

fn asset_repository_access_error(error: ProviderError, repository: &str) -> ProviderError {
    match error {
        ProviderError::Authentication {
            connection_id,
            message,
        } if message
            .to_ascii_lowercase()
            .contains("resource not accessible by integration") =>
        {
            ProviderError::Authentication {
                connection_id,
                message: format!(
                    "Cannot write attachment to {repository}: the Hot Sheet GitHub App needs Contents (read and write) permission and access to this repository. The app owner must enable Contents permission, and the installation owner must approve the update before retrying. GitHub said: {message}"
                ),
            }
        }
        other => other,
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct GitHubIssue {
    number: u64,
    /// GraphQL id, needed only by `deleteIssue` (GH-5).
    #[serde(default)]
    node_id: Option<String>,
    title: String,
    body: Option<String>,
    state: String,
    state_reason: Option<String>,
    html_url: String,
    created_at: String,
    updated_at: String,
    closed_at: Option<String>,
    #[serde(default)]
    labels: Vec<GitHubLabel>,
    #[serde(default)]
    assignees: Vec<GitHubUser>,
    pull_request: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct GitHubLabel {
    name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct GitHubUser {
    login: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubContentWrite {
    content: GitHubContentFile,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AttachmentRevisionManifest {
    base_comment_revision: String,
    body: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubContentFile {
    path: String,
    sha: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    content: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubBlob {
    content: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubIssueEvent {
    event: String,
    created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubComment {
    id: u64,
    body: String,
    created_at: String,
    #[serde(default)]
    updated_at: Option<String>,
}

fn attachment_comment_revision(body: &str) -> String {
    format!("{:x}", Sha256::digest(body.as_bytes()))
}

fn github_capabilities(attachments: bool, groups: bool) -> ProviderCapabilities {
    ProviderCapabilities {
        native_store: false,
        // HS2-PQ4A2C: through `hs-group:<id>` labels when the connection turns them on.
        groups,
        create: true,
        update: true,
        close: true,
        notes: true,
        note_kind_edit: false,
        note_response_link: false,
        note_edit: false,
        note_delete: false,
        // The original asset stays immutable while markup updates the marked comment.
        attachments,
        attachment_edit: false,
        attachment_delete: false,
        attachment_crop: attachments,
        assignment: true,
        review_requests: false,
        dependencies: false,
        up_next: true,
        close_reasons: true,
        claims: false,
        advisory_claims: false,
        atomic_batch: false,
        not_working_report: false,
        // Note confidence round-trips through the Hot Sheet comment trailer (HS2-5YNASC).
        note_confidence: true,
        ai_feedback: false,
        offline_mutation: false,
        write_behind: false,
        history: true,
        // HS2-SGQ183: inbound HMAC delivery exists, but a descriptor cannot prove the
        // external callback is reachable and still installed; coordination stays off.
        watch: false,
        provider_idempotency: false,
        query_fields: [
            "status",
            "priority",
            "up_next",
            "category",
            "tags",
            "assignee",
            "close_reason",
            "closed",
            "created_at",
            "updated_at",
        ]
        .into_iter()
        .chain(groups.then_some("group"))
        .map(str::to_string)
        .collect(),
        due_dates: false,
        milestones: false,
    }
}

fn validate_number(native_id: &str) -> Result<(), ProviderError> {
    native_id
        .parse::<u64>()
        .map(|_| ())
        .map_err(|_| ProviderError::InvalidNativeId {
            provider: "github",
            id: native_id.into(),
        })
}

fn parse_priority(value: &str) -> Option<Priority> {
    common::parse_priority(ProviderHttpPolicy::GitHub, value)
}

fn priority_name(priority: Priority) -> &'static str {
    common::priority_name(ProviderHttpPolicy::GitHub, priority)
}

/// An issue's label names, in the issue's order.
fn label_names(issue: &GitHubIssue) -> Vec<String> {
    issue
        .labels
        .iter()
        .map(|label| label.name.clone())
        .collect()
}

fn mapped_label(labels: &[String], prefix: &str) -> Option<String> {
    labels
        .iter()
        .find_map(|label| label.strip_prefix(prefix).map(str::to_string))
}

/// Label prefix carrying the canonical ticket of a duplicate close (`duplicate-of:<ref>`).
const DUPLICATE_OF_PREFIX: &str = "duplicate-of:";

/// Prefixes of the labels the provider owns. They carry Hot Sheet state GitHub has no field
/// for and are never surfaced as ordinary tags.
const PROVIDER_LABEL_PREFIXES: [&str; 6] = [
    "category:",
    "priority:",
    "status:",
    "closed:",
    DUPLICATE_OF_PREFIX,
    trash::DELETED_FROM_PREFIX,
];

fn is_provider_label(label: &str) -> bool {
    label == "up-next"
        || PROVIDER_LABEL_PREFIXES
            .iter()
            .any(|prefix| label.starts_with(prefix))
}

/// Whether a Hot Sheet status is represented by a closed GitHub issue.
fn closes_issue(status: Status) -> bool {
    matches!(
        status,
        Status::Completed | Status::Verified | Status::Archive | Status::Deleted
    )
}

/// The `status:` label for states GitHub's open/closed pair cannot express on its own.
/// Started and Backlog qualify an open issue; Verified and Archived qualify a closed one.
fn status_label(status: Status) -> Option<&'static str> {
    match status {
        Status::Started => Some("status:started"),
        Status::Backlog => Some("status:backlog"),
        Status::Verified => Some("status:verified"),
        Status::Archive => Some("status:archived"),
        Status::Deleted => Some(trash::TRASH_LABEL),
        Status::NotStarted | Status::Completed | Status::Moved => None,
    }
}

/// The `closed:` label that keeps the exact Hot Sheet close reason beside GitHub's coarser
/// `not_planned`. Completed and Not planned are GitHub's own reasons and need no label.
fn close_reason_label(reason: CloseReason) -> Option<&'static str> {
    match reason {
        CloseReason::Completed | CloseReason::NotPlanned => None,
        CloseReason::Duplicate => Some("closed:duplicate"),
        CloseReason::Obsolete => Some("closed:obsolete"),
        CloseReason::WorksAsDesigned => Some("closed:works-as-designed"),
    }
}

fn close_reason_from_labels(labels: &[String]) -> Option<CloseReason> {
    labels.iter().find_map(|label| match label.as_str() {
        "closed:duplicate" => Some(CloseReason::Duplicate),
        "closed:obsolete" => Some(CloseReason::Obsolete),
        "closed:works-as-designed" => Some(CloseReason::WorksAsDesigned),
        // Only a Trash issue carries these: Trash overwrites GitHub's own reason (GH-5).
        "closed:completed" => Some(CloseReason::Completed),
        "closed:not-planned" => Some(CloseReason::NotPlanned),
        _ => None,
    })
}

/// The Hot Sheet status of an issue: `state` decides open/closed and a `status:` label
/// refines it. A stale open-only label on a closed issue (or vice versa) is ignored.
fn issue_status(state: &str, labels: &[String]) -> Status {
    let has = |name: &str| labels.iter().any(|label| label == name);
    if state == "closed" {
        if has(trash::TRASH_LABEL) {
            Status::Deleted
        } else if has("status:verified") {
            Status::Verified
        } else if has("status:archived") {
            Status::Archive
        } else {
            Status::Completed
        }
    } else if has("status:started") {
        Status::Started
    } else if has("status:backlog") {
        Status::Backlog
    } else {
        Status::NotStarted
    }
}

fn mapped_labels(
    category: &str,
    priority: Priority,
    tags: &[String],
    status: Option<Status>,
    up_next: bool,
    close_reason: Option<CloseReason>,
    duplicate_of: Option<&str>,
) -> Vec<String> {
    let mut labels = tags
        .iter()
        .filter(|tag| !is_provider_label(tag))
        .cloned()
        .collect::<Vec<_>>();
    labels.push(format!("category:{category}"));
    labels.push(format!("priority:{}", priority_name(priority)));
    if let Some(label) = status.and_then(status_label) {
        labels.push(label.into());
    }
    if up_next && status.is_some_and(Status::is_active) {
        labels.push("up-next".into());
    }
    if let Some(label) = close_reason.and_then(close_reason_label) {
        labels.push(label.into());
    }
    if let Some(target) = duplicate_of.filter(|target| !target.is_empty()) {
        labels.push(format!("{DUPLICATE_OF_PREFIX}{target}"));
    }
    labels.sort();
    labels.dedup();
    labels
}

fn github_message(body: &str) -> String {
    http_failure::response_message(ProviderHttpPolicy::GitHub, body)
}

pub(crate) fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|part| {
        let (url, relation) = part.trim().split_once(';')?;
        (relation.trim() == "rel=\"next\"").then(|| {
            let url = url.trim();
            url.strip_prefix('<')
                .and_then(|url| url.strip_suffix('>'))
                .unwrap_or(url)
                .to_owned()
        })
    })
}

/// GitHub records only `completed` or `not_planned`; every Hot Sheet reason that means
/// "no change was made" (not planned, duplicate, obsolete, works as designed) closes as
/// `not_planned`.
fn github_state_reason(reason: CloseReason) -> &'static str {
    match reason {
        CloseReason::Completed => "completed",
        CloseReason::NotPlanned
        | CloseReason::Obsolete
        | CloseReason::Duplicate
        | CloseReason::WorksAsDesigned => "not_planned",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_cqne4e_response_debug_redacts_credential_headers() {
        let headers: HashMap<String, String> = [
            ("set-cookie", "session=synthetic-cookie"),
            ("x-ratelimit-remaining", "42"),
        ]
        .into_iter()
        .map(|(n, v)| (n.to_owned(), v.to_owned()))
        .collect();
        let text = HttpResponse {
            status: 200,
            headers: headers.clone(),
            body: "{}".into(),
        };
        let binary = BinaryResponse {
            status: 200,
            headers,
            body: vec![1, 2, 3],
        };
        for printed in [format!("{text:?}"), format!("{binary:?}")] {
            assert!(!printed.contains("synthetic"), "{printed}");
            assert!(
                printed.contains(r#"("set-cookie", <redacted>)"#),
                "{printed}"
            );
            assert!(
                printed.contains(r#"("x-ratelimit-remaining", "42")"#),
                "{printed}"
            );
        }
        assert!(format!("{binary:?}").contains("<3 bytes>"));
    }

    #[test]
    fn a_non_numeric_id_is_rejected_as_a_github_id_shape_mismatch() {
        // HS2-GKERTK: the error names the provider that rejected the id, so a git ULID probed
        // against a linked GitHub source is not reported as a git-provider failure.
        let error = validate_number("01M3NAHJV0JM0QR0FHWYW6H1B2").unwrap_err();
        assert!(matches!(
            error,
            ProviderError::InvalidNativeId {
                provider: "github",
                ..
            }
        ));
        assert_eq!(
            error.to_string(),
            "invalid native id '01M3NAHJV0JM0QR0FHWYW6H1B2' for the github provider"
        );
        assert!(validate_number("42").is_ok());
    }

    #[test]
    fn close_reasons_map_to_githubs_two_state_reasons() {
        assert_eq!(github_state_reason(CloseReason::Completed), "completed");
        for reason in [
            CloseReason::NotPlanned,
            CloseReason::Duplicate,
            CloseReason::Obsolete,
            CloseReason::WorksAsDesigned,
        ] {
            assert_eq!(github_state_reason(reason), "not_planned", "{reason:?}");
        }
    }
    use std::collections::VecDeque;
    use std::sync::Mutex;

    type RecordedRequest = (String, String, Vec<(String, String)>, Option<Value>);

    #[derive(Default)]
    struct FakeTransport {
        responses: Mutex<VecDeque<HttpResponse>>,
        requests: Mutex<Vec<RecordedRequest>>,
    }

    impl FakeTransport {
        fn with(responses: Vec<HttpResponse>) -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(responses.into()),
                requests: Mutex::new(vec![]),
            })
        }
    }

    impl GitHubTransport for FakeTransport {
        fn request(
            &self,
            method: &str,
            url: &str,
            headers: &[(&str, String)],
            body: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            self.requests.lock_or_recover().push((
                method.into(),
                url.into(),
                headers
                    .iter()
                    .map(|(name, value)| ((*name).into(), value.clone()))
                    .collect(),
                body.cloned(),
            ));
            self.responses
                .lock_or_recover()
                .pop_front()
                .ok_or_else(|| "unexpected request".into())
        }
    }

    struct BatchTransport(Arc<FakeTransport>);

    impl GitHubTransport for BatchTransport {
        fn supports_manifest_batching(&self) -> bool {
            true
        }

        fn request(
            &self,
            method: &str,
            url: &str,
            headers: &[(&str, String)],
            body: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            self.0.request(method, url, headers, body)
        }
    }

    struct DelayedTransport {
        inner: Arc<FakeTransport>,
        read_delay: Duration,
        write_delay: Duration,
    }

    impl GitHubTransport for DelayedTransport {
        fn request(
            &self,
            method: &str,
            url: &str,
            headers: &[(&str, String)],
            body: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            std::thread::sleep(if method == "GET" {
                self.read_delay
            } else {
                self.write_delay
            });
            self.inner.request(method, url, headers, body)
        }
    }

    fn response(status: u16, body: Value) -> HttpResponse {
        HttpResponse {
            status,
            headers: HashMap::new(),
            body: body.to_string(),
        }
    }

    #[test]
    fn timed_update_separates_remote_read_token_write_and_acknowledgement() {
        let inner = FakeTransport::with(vec![
            response(200, issue(42, "before", "details")),
            response(200, issue(42, "after", "details")),
        ]);
        let github = provider(Arc::new(DelayedTransport {
            inner,
            read_delay: Duration::from_millis(3),
            write_delay: Duration::from_millis(5),
        }));
        let (ticket, timing) = github
            .update_timed(
                "42",
                Timestamp::new("2026-10-08T00:00:00Z"),
                ProviderPatch {
                    title: Some("after".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(ticket.title, "after");
        assert!(timing.remote_read >= Duration::from_millis(3));
        assert!(timing.remote_write >= Duration::from_millis(5));
        assert!(timing.token_check <= timing.remote_read);
        assert_eq!(timing.queue_wait, Duration::ZERO);
    }

    fn issue(number: u64, title: &str, body: &str) -> Value {
        json!({
            "number": number,
            "title": title,
            "body": body,
            "state": "open",
            "state_reason": null,
            "html_url": format!("https://github.com/acme/widgets/issues/{number}"),
            "created_at": "2026-08-26T00:00:00Z",
            "updated_at": "2026-08-26T00:01:00Z",
            "closed_at": null,
            "labels": [{"name":"category:bug"},{"name":"priority:high"},{"name":"customer"}],
            "assignees": [{"login":"octocat"}],
            "pull_request": null
        })
    }

    fn provider(transport: Arc<dyn GitHubTransport>) -> GitHubProvider {
        let mut config = GitHubConfig::new("github-main", "acme/widgets", "test-token");
        config.api_base = "https://api.test".into();
        GitHubProvider::new(config, transport)
    }

    #[test]
    fn hs2_2yam7f_malformed_github_json_remains_a_conflict() {
        let transport = FakeTransport::with(vec![HttpResponse {
            status: 200,
            headers: HashMap::new(),
            body: "not-json".into(),
        }]);
        assert!(matches!(
            provider(transport).issue("42"),
            Err(ProviderError::Conflict { message, .. })
                if message.starts_with("invalid GitHub response:")
        ));
    }

    #[test]
    fn assignment_uses_native_issue_patch() {
        let transport =
            FakeTransport::with(vec![response(200, issue(42, "broken widget", "details"))]);
        let github = provider(transport.clone());
        let ticket = github
            .assign(
                "42",
                Timestamp::new("2026-10-08T00:00:00Z"),
                Some(vec!["octocat".into()]),
                vec![],
            )
            .unwrap();
        assert_eq!(ticket.assignees, vec!["octocat"]);
        let requests = transport.requests.lock_or_recover();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0, "PATCH");
        assert_eq!(
            requests[0].1,
            "https://api.test/repos/acme/widgets/issues/42"
        );
        assert_eq!(
            requests[0].3.as_ref().unwrap()["assignees"],
            json!(["octocat"])
        );
    }

    #[test]
    fn hs2_bpkm76_assign_current_github_credential_user() {
        let transport = FakeTransport::with(vec![
            response(200, json!({"login":"octocat"})),
            response(200, issue(42, "example", "details")),
        ]);
        let ticket = provider(transport.clone())
            .assign_current_user("42")
            .unwrap();
        assert_eq!(ticket.assignees, vec!["octocat"]);
        let requests = transport.requests.lock_or_recover();
        assert_eq!(requests[0].0, "GET");
        assert_eq!(requests[0].1, "https://api.test/user");
        assert_eq!(requests[1].0, "POST");
        assert_eq!(
            requests[1].1,
            "https://api.test/repos/acme/widgets/issues/42/assignees"
        );
        assert_eq!(requests[1].3, Some(json!({"assignees":["octocat"]})));
    }

    #[test]
    fn maps_native_issue_comments_labels_identity_and_authorization() {
        let transport = FakeTransport::with(vec![
            response(200, issue(42, "broken widget", "details")),
            response(
                200,
                json!([{"id":91,"body":"investigating\n\n<!-- hotsheet-note-id:x -->","created_at":"2026-08-26T00:02:00Z"}]),
            ),
        ]);
        let ticket = provider(transport.clone()).get("42").unwrap();
        assert_eq!(ticket.qualified_id, "github-main:42");
        assert_eq!(
            ticket.native_url.as_deref(),
            Some("https://github.com/acme/widgets/issues/42")
        );
        assert_eq!(ticket.category, "bug");
        assert_eq!(ticket.priority, Priority::High);
        assert_eq!(ticket.tags, ["customer"]);
        assert_eq!(ticket.assignees, ["octocat"]);
        assert_eq!(ticket.notes[0].text, "investigating");
        let requests = transport.requests.lock_or_recover();
        assert!(
            requests[0]
                .2
                .iter()
                .any(|(name, value)| name == "Authorization" && value == "Bearer test-token")
        );
    }

    #[test]
    fn up_next_label_survives_edits_and_clears_on_close() {
        let open = issue(42, "widget", "details");
        let mut queued = open.clone();
        queued["labels"] = json!([
            {"name":"category:bug"}, {"name":"priority:high"},
            {"name":"customer"}, {"name":"up-next"}
        ]);
        let mut closed = queued.clone();
        closed["state"] = json!("closed");
        closed["closed_at"] = json!("2026-08-27T00:00:00Z");
        closed["labels"] = json!([
            {"name":"category:bug"}, {"name":"priority:high"}, {"name":"customer"}
        ]);
        let transport = FakeTransport::with(vec![
            response(200, open.clone()),
            response(200, queued.clone()),
            response(200, queued.clone()),
            response(200, queued.clone()),
            response(200, queued.clone()),
            response(200, open.clone()),
            response(200, open.clone()),
            response(200, queued.clone()),
            response(200, queued.clone()),
            response(200, closed),
        ]);
        let github = provider(transport.clone());
        let now = Timestamp::new("2026-08-28T00:00:00Z");
        assert!(
            github
                .update(
                    "42",
                    now.clone(),
                    ProviderPatch {
                        up_next: Some(true),
                        ..Default::default()
                    }
                )
                .unwrap()
                .up_next
        );
        assert!(
            github
                .update(
                    "42",
                    now.clone(),
                    ProviderPatch {
                        title: Some("renamed".into()),
                        ..Default::default()
                    }
                )
                .unwrap()
                .up_next
        );
        assert!(
            !github
                .update(
                    "42",
                    now.clone(),
                    ProviderPatch {
                        up_next: Some(false),
                        ..Default::default()
                    }
                )
                .unwrap()
                .up_next
        );
        assert!(
            github
                .update(
                    "42",
                    now.clone(),
                    ProviderPatch {
                        up_next: Some(true),
                        ..Default::default()
                    }
                )
                .unwrap()
                .up_next
        );
        assert!(
            !github
                .close("42", now, CloseReason::Completed, None)
                .unwrap()
                .up_next
        );
        for index in [1, 3, 5, 7, 9] {
            let labels = label_names(&patch_body(&transport, index));
            assert_eq!(
                labels.contains(&"up-next".to_string()),
                index < 5 || index == 7
            );
            assert!(labels.contains(&"customer".to_string()));
        }
        assert!(!is_provider_label("up-next-extra"));
    }

    #[test]
    fn up_next_query_reads_only_active_labeled_issues() {
        let mut queued = issue(42, "queued", "details");
        queued["labels"] = json!([{"name":"up-next"}, {"name":"customer"}]);
        let mut closed = queued.clone();
        closed["number"] = json!(43);
        closed["state"] = json!("closed");
        closed["closed_at"] = json!("2026-08-27T00:00:00Z");
        let issues = json!([issue(41, "plain", "details"), queued, closed]);
        let transport =
            FakeTransport::with(vec![response(200, issues.clone()), response(200, issues)]);
        let github = provider(transport.clone());
        let query = TicketQuery {
            up_next_only: true,
            ..Default::default()
        };
        let rows = github.query(&query).unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| row.native_id.as_str())
                .collect::<Vec<_>>(),
            ["42"]
        );
        assert!(rows[0].tags.contains(&"customer".to_string()));
        assert!(!rows[0].tags.contains(&"up-next".to_string()));
        let page = github
            .query_page(
                &TicketQuery {
                    open_only: true,
                    ..query
                },
                None,
                41,
            )
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].native_id, "42");
        let requests = transport.requests.lock_or_recover();
        assert!(requests[0].1.contains("state=all"));
        assert!(
            requests[1]
                .1
                .contains("state=open&labels=up-next&direction=asc&per_page=41")
        );
    }

    /// HS2-6QJ59C: a positive-offset bound reaches GitHub as UTC (no `+` to decode as a
    /// space) and the post-filter keeps rows by instant, whatever offset they carry.
    #[test]
    fn hs2_6qj59c_updated_after_is_utc_natively_and_by_instant_locally() {
        let at = |number: u64, updated: &str| {
            let mut row = issue(number, "row", "details");
            row["updated_at"] = json!(updated);
            row
        };
        let rows = json!([
            at(1, "2026-08-01T03:00:00Z"),
            at(2, "2026-08-01T01:00:00Z"),
            at(3, "2026-08-01T05:00:00+02:00"),
            at(4, "2026-08-01T02:00:00Z"),
        ]);
        let transport = FakeTransport::with(vec![response(200, rows.clone()), response(200, rows)]);
        let github = provider(transport.clone());
        let query = TicketQuery {
            updated_after: Some("2026-08-01T10:00:00+08:00".into()),
            ..Default::default()
        };
        let ids = |rows: &[ApiTicket]| {
            let mut ids = rows
                .iter()
                .map(|row| row.native_id.clone())
                .collect::<Vec<_>>();
            ids.sort();
            ids
        };
        assert_eq!(ids(&github.query(&query).unwrap()), ["1", "3", "4"]);
        assert_eq!(
            ids(&github.query_page(&query, None, 100).unwrap().items),
            ["1", "3", "4"]
        );
        for (_, url, _, _) in transport.requests.lock_or_recover().iter() {
            assert!(url.contains("since=2026-08-01T02:00:00Z"), "{url}");
            assert!(!url.contains('+'), "{url}");
        }
    }

    /// HS2-Z3SBRQ: an AI author's FEEDBACK NEEDED comment carries the author in its
    /// metadata and reads back as the note's actor; a person's plain comment records none.
    #[test]
    fn hs2_z3sbrq_the_ai_author_rides_on_the_comment() {
        let note_id = hotsheet_model::Ulid::new();
        let actor = hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("claude-planner".into()),
            on_behalf_of: None,
        };
        let mut composed = note_trailer::compose_explicit_feedback_comment(
            "Which one?",
            None,
            note_id,
            NoteKind::FeedbackNeeded,
            None,
            true,
        );
        note_trailer::append_note_actor(&mut composed, Some(&actor));
        let transport = FakeTransport::with(vec![
            response(200, json!([])),
            response(201, json!({"id": 91})),
            response(200, issue(42, "widget", "details")),
            response(
                200,
                json!([
                    {"id":91,"body":composed,"created_at":"2026-08-26T00:02:00Z"},
                    {"id":92,"body":"Use A","created_at":"2026-08-26T00:03:00Z"}
                ]),
            ),
        ]);
        let github = provider(transport.clone());
        let ticket = github
            .add_note_with_metadata(
                "42",
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:02:00Z"),
                    generated_id: note_id,
                },
                NoteKind::FeedbackNeeded,
                NoteMetadataInput {
                    kind_explicit: true,
                    actor: Some(actor.clone()),
                    ..NoteMetadataInput::default()
                },
                "Which one?".into(),
            )
            .unwrap();
        let requests = transport.requests.lock_or_recover();
        assert_eq!(requests[1].0, "POST");
        assert_eq!(requests[1].3.as_ref().unwrap()["body"], composed);
        assert!(composed.ends_with(&format!(
            "<!-- hotsheet-note-actor:ai:{} -->",
            "claude-planner"
                .bytes()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        )));
        assert_eq!(ticket.notes[0].actor, Some(actor));
        assert!(ticket.notes[0].feedback_request);
        assert_eq!(ticket.notes[0].text, "Which one?");
        assert_eq!(ticket.notes[1].actor, None);
    }

    /// HS2-5YNASC: a scored note is written with a `Confidence: NN%` trailer and read back
    /// into `confidence`; a human comment ending in the same words is never a score.
    #[test]
    fn hs2_cv5nmc_explicit_kind_roundtrip_and_kind_edit_refusal() {
        let note_id = hotsheet_model::Ulid::new();
        let written = note_trailer::compose_explicit_feedback_comment(
            "not FEEDBACK NEEDED",
            Some(hotsheet_model::Confidence::new(82).unwrap()),
            note_id,
            NoteKind::Regular,
            None,
            true,
        );
        let transport = FakeTransport::with(vec![
            response(200, json!([])),
            response(201, json!({"id": 91})),
            response(200, closed_issue(42, "completed", &[])),
            response(
                200,
                json!([
                    {"id":91,"body":written,"created_at":"2026-08-26T00:02:00Z"},
                    {"id":92,"body":"Agreed.\n\nConfidence: 99%","created_at":"2026-08-26T00:03:00Z"}
                ]),
            ),
            // A scored completed issue reads its reopen history (HS2-N3RMTV): none here.
            response(
                200,
                json!([{"event":"closed","created_at":"2026-08-27T00:00:00Z"}]),
            ),
        ]);
        let github = provider(transport.clone());
        assert!(github.supports_note_confidence());
        assert!(!github.descriptor().capabilities.note_kind_edit);
        // HS2-J4G9GB: linking an existing note is explicitly unsupported, never silent.
        assert!(!github.descriptor().capabilities.note_response_link);
        assert!(matches!(
            github.edit_note_with_metadata(
                "42",
                "91",
                Timestamp::new("2026-10-26T00:00:00Z"),
                hotsheet_ticketing::ops::NoteEditInput {
                    response_to: Some(Some("90".into())),
                    ..Default::default()
                }
            ),
            Err(ProviderError::Unsupported {
                capability: "note_response_link",
                ..
            })
        ));
        assert!(matches!(
            github.edit_note_with_metadata(
                "42",
                "91",
                Timestamp::new("2026-10-26T00:00:00Z"),
                hotsheet_ticketing::ops::NoteEditInput {
                    kind: Some(NoteKind::Regular),
                    ..Default::default()
                }
            ),
            Err(ProviderError::Unsupported {
                capability: "note_kind_edit",
                ..
            })
        ));

        let ticket = github
            .add_note_with_metadata(
                "42",
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:02:00Z"),
                    generated_id: note_id,
                },
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: true,
                    human_edited: false,
                    summary: None,
                    confidence: Some(hotsheet_model::Confidence::new(82).unwrap()),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "not FEEDBACK NEEDED".into(),
            )
            .unwrap();
        let requests = transport.requests.lock_or_recover();
        assert_eq!(requests[1].0, "POST");
        assert_eq!(
            requests[1].3.as_ref().unwrap()["body"],
            format!(
                "not FEEDBACK NEEDED\n\nConfidence: 82%\n\n<!-- hotsheet-note-id:{note_id} -->\n<!-- hotsheet-note-kind:regular -->"
            )
        );
        assert_eq!(ticket.notes[0].text, "not FEEDBACK NEEDED");
        assert_eq!(ticket.notes[0].kind, NoteKind::Regular);
        assert!(ticket.notes[0].kind_explicit);
        assert!(!ticket.notes[0].feedback_request);
        assert_eq!(ticket.notes[0].confidence, Some(82));
        assert_eq!(ticket.notes[1].text, "Agreed.\n\nConfidence: 99%");
        assert_eq!(ticket.notes[1].confidence, None);
        assert_eq!(ticket.latest_confidence, Some(82));
        assert!(
            requests[4]
                .1
                .ends_with("/issues/42/events?per_page=100&page=1")
        );
    }

    #[test]
    fn note_confidence_round_trips_through_a_comment_trailer() {
        let note_id = hotsheet_model::Ulid::new();
        let written = note_trailer::compose_comment(
            "## Result\nDone.",
            Some(hotsheet_model::Confidence::new(82).unwrap()),
            note_id,
        );
        let transport = FakeTransport::with(vec![
            response(200, json!([])),
            response(201, json!({"id": 91})),
            response(200, closed_issue(42, "completed", &[])),
            response(
                200,
                json!([
                    {"id":91,"body":written,"created_at":"2026-08-26T00:02:00Z"},
                    {"id":92,"body":"Agreed.\n\nConfidence: 99%","created_at":"2026-08-26T00:03:00Z"}
                ]),
            ),
            // A scored completed issue reads its reopen history (HS2-N3RMTV): none here.
            response(
                200,
                json!([{"event":"closed","created_at":"2026-08-27T00:00:00Z"}]),
            ),
        ]);
        let github = provider(transport.clone());
        assert!(github.supports_note_confidence());
        let ticket = github
            .add_note_with_metadata(
                "42",
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:02:00Z"),
                    generated_id: note_id,
                },
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: false,
                    human_edited: false,
                    summary: None,
                    confidence: Some(hotsheet_model::Confidence::new(82).unwrap()),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "## Result\nDone.".into(),
            )
            .unwrap();
        let requests = transport.requests.lock_or_recover();
        assert_eq!(requests[1].0, "POST");
        assert_eq!(
            requests[1].3.as_ref().unwrap()["body"],
            format!("## Result\nDone.\n\nConfidence: 82%\n\n<!-- hotsheet-note-id:{note_id} -->")
        );
        assert_eq!(ticket.notes[0].text, "## Result\nDone.");
        assert_eq!(ticket.notes[0].confidence, Some(82));
        assert_eq!(ticket.notes[1].text, "Agreed.\n\nConfidence: 99%");
        assert_eq!(ticket.notes[1].confidence, None);
        assert_eq!(ticket.latest_confidence, Some(82));
        assert!(
            requests[4]
                .1
                .ends_with("/issues/42/events?per_page=100&page=1")
        );
    }

    fn scored_comment(id: u64, score: u64, created_at: &str) -> Value {
        let body = note_trailer::compose_comment(
            "Done.",
            Some(hotsheet_model::Confidence::new(score).unwrap()),
            hotsheet_model::Ulid::new(),
        );
        json!({"id": id, "body": body, "created_at": created_at})
    }

    fn event(event: &str, created_at: &str) -> Value {
        json!({"event": event, "created_at": created_at})
    }

    /// HS2-N3RMTV: complete (scored) → reopen → re-complete without a new score reports no
    /// confidence; a score written after the reopen wins. The `reopened` event sits on the
    /// second events page, so the history is read to its end.
    #[test]
    fn latest_confidence_is_bounded_by_the_latest_reopen_event() {
        let full_page = (0..100)
            .map(|index| event("labeled", &format!("2026-08-26T00:00:{:02}Z", index % 60)))
            .collect::<Vec<_>>();
        let history = |tail: Vec<Value>| {
            vec![
                response(200, json!(full_page)),
                response(
                    200,
                    json!(
                        [
                            vec![
                                event("closed", "2026-08-26T01:00:00Z"),
                                event("reopened", "2026-08-26T02:00:00Z"),
                            ],
                            tail
                        ]
                        .concat()
                    ),
                ),
            ]
        };
        let old_score = scored_comment(91, 80, "2026-08-26T00:30:00Z");
        let unscored = json!({"id":92,"body":"Back on it.","created_at":"2026-08-26T02:30:00Z"});
        let mut responses = vec![
            response(200, closed_issue(42, "completed", &[])),
            response(200, json!([old_score.clone(), unscored.clone()])),
        ];
        responses.extend(history(vec![event("closed", "2026-08-26T03:00:00Z")]));
        responses.push(response(200, closed_issue(42, "completed", &[])));
        responses.push(response(
            200,
            json!([
                old_score,
                unscored,
                scored_comment(93, 95, "2026-08-26T02:45:00Z")
            ]),
        ));
        responses.extend(history(vec![event("closed", "2026-08-26T03:00:00Z")]));
        let transport = FakeTransport::with(responses);
        let github = provider(transport.clone());

        let recompleted = github.get("42").unwrap();
        assert_eq!(recompleted.notes[0].confidence, Some(80));
        assert_eq!(
            recompleted.latest_confidence, None,
            "the pre-reopen score does not survive the re-completion"
        );
        assert_eq!(github.get("42").unwrap().latest_confidence, Some(95));
        let requests = transport.requests.lock_or_recover();
        assert!(
            requests[2]
                .1
                .ends_with("/issues/42/events?per_page=100&page=1")
        );
        assert!(
            requests[3]
                .1
                .ends_with("/issues/42/events?per_page=100&page=2")
        );
        assert_eq!(requests.len(), 8);
    }

    fn plain_comments(from: u64, count: u64) -> Vec<Value> {
        (from..from + count)
            .map(|id| json!({"id": id, "body": format!("note {id}"), "created_at": "2026-08-26T00:00:00Z"}))
            .collect()
    }

    fn note_ctx(id: hotsheet_model::Ulid) -> MutationContext {
        MutationContext {
            now: Timestamp::new("2026-08-27T00:00:00Z"),
            generated_id: id,
        }
    }

    /// HS2-9GS5TS: comments past the first 100 (the newest, in ascending order) are read, so
    /// the latest scored note still sets `latest_confidence`.
    #[test]
    fn detail_read_follows_comment_pages_to_the_newest_scored_note() {
        let transport = FakeTransport::with(vec![
            response(200, closed_issue(42, "completed", &[])),
            response(200, json!(plain_comments(1, 100))),
            response(
                200,
                json!([scored_comment(101, 90, "2026-08-26T05:00:00Z")]),
            ),
            response(200, json!([])),
        ]);
        let ticket = provider(transport.clone()).get("42").unwrap();
        assert_eq!(ticket.notes.len(), 101);
        assert_eq!(ticket.notes[100].confidence, Some(90));
        assert_eq!(ticket.latest_confidence, Some(90));
        let requests = transport.requests.lock_or_recover();
        assert!(
            requests[1]
                .1
                .ends_with("/issues/42/comments?per_page=100&page=1")
        );
        assert!(
            requests[2]
                .1
                .ends_with("/issues/42/comments?per_page=100&page=2")
        );
        assert!(
            requests[3]
                .1
                .ends_with("/issues/42/events?per_page=100&page=1")
        );
        assert_eq!(requests.len(), 4);
    }

    /// Page boundaries: exactly one full page needs one empty follow-up; a short page ends it.
    #[test]
    fn comment_paging_stops_at_a_short_or_empty_page() {
        let transport = FakeTransport::with(vec![
            response(200, issue(42, "full page", "details")),
            response(200, json!(plain_comments(1, 100))),
            response(200, json!([])),
            response(200, issue(42, "short page", "details")),
            response(200, json!(plain_comments(1, 99))),
        ]);
        let github = provider(transport.clone());
        assert_eq!(github.get("42").unwrap().notes.len(), 100);
        assert_eq!(github.get("42").unwrap().notes.len(), 99);
        let requests = transport.requests.lock_or_recover();
        assert!(
            requests[2]
                .1
                .ends_with("/issues/42/comments?per_page=100&page=2")
        );
        assert_eq!(requests.len(), 5);
    }

    /// The `add_note` retry finds its idempotency marker on the second page and posts nothing.
    #[test]
    fn add_note_retry_finds_its_marker_past_the_first_comment_page() {
        let note_id = hotsheet_model::Ulid::new();
        let marker = json!({
            "id": 101,
            "body": format!("Done.\n\n{}", note_trailer::note_marker(note_id)),
            "created_at": "2026-08-26T05:00:00Z"
        });
        let transport = FakeTransport::with(vec![
            response(200, json!(plain_comments(1, 100))),
            response(200, json!([marker.clone()])),
            response(200, issue(42, "retried", "details")),
            response(200, json!(plain_comments(1, 100))),
            response(200, json!([marker])),
        ]);
        let ticket = provider(transport.clone())
            .add_note("42", note_ctx(note_id), NoteKind::Regular, "Done.".into())
            .unwrap();
        assert_eq!(ticket.notes.len(), 101);
        let requests = transport.requests.lock_or_recover();
        assert!(
            requests.iter().all(|request| request.0 == "GET"),
            "no duplicate POST"
        );
        assert_eq!(requests.len(), 5);
    }
    /// An open issue, or a closed one without a scored comment, never pays for history.
    #[test]
    fn unscored_or_open_issues_skip_the_history_request() {
        let transport = FakeTransport::with(vec![
            response(200, issue(42, "open widget", "details")),
            response(200, json!([scored_comment(91, 80, "2026-08-26T00:30:00Z")])),
            response(200, closed_issue(42, "completed", &[])),
            response(
                200,
                json!([{"id":92,"body":"plain","created_at":"2026-08-26T00:30:00Z"}]),
            ),
        ]);
        let github = provider(transport.clone());
        assert_eq!(github.get("42").unwrap().latest_confidence, None);
        assert_eq!(github.get("42").unwrap().latest_confidence, None);
        assert_eq!(transport.requests.lock_or_recover().len(), 4);
    }

    fn closed_issue(number: u64, state_reason: &str, labels: &[&str]) -> Value {
        let mut value = issue(number, "closed widget", "details");
        value["state"] = json!("closed");
        value["state_reason"] = json!(state_reason);
        value["closed_at"] = json!("2026-08-27T00:00:00Z");
        value["labels"] = json!(
            labels
                .iter()
                .map(|name| json!({"name": name}))
                .collect::<Vec<_>>()
        );
        value
    }

    fn patch_body(transport: &FakeTransport, index: usize) -> Value {
        let requests = transport.requests.lock_or_recover();
        assert_eq!(requests[index].0, "PATCH", "request {index} is a PATCH");
        requests[index].3.clone().expect("PATCH body")
    }

    fn label_names(body: &Value) -> Vec<String> {
        body["labels"]
            .as_array()
            .expect("labels array")
            .iter()
            .map(|label| label.as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn closed_issues_read_status_and_exact_close_reason_from_provider_labels() {
        // HS2-K8R3T8: GitHub only has open/closed plus completed/not_planned, so Verified,
        // Archived, Duplicate, Obsolete, and Works as designed ride on provider-owned labels.
        type Case = (
            &'static str,
            &'static [&'static str],
            Status,
            CloseReason,
            Option<&'static str>,
        );
        let cases: [Case; 6] = [
            (
                "completed",
                &["category:bug"],
                Status::Completed,
                CloseReason::Completed,
                None,
            ),
            (
                "not_planned",
                &["category:bug"],
                Status::Completed,
                CloseReason::NotPlanned,
                None,
            ),
            (
                "not_planned",
                &[
                    "category:bug",
                    "status:verified",
                    "closed:works-as-designed",
                    "customer",
                ],
                Status::Verified,
                CloseReason::WorksAsDesigned,
                None,
            ),
            (
                "completed",
                &["category:bug", "status:archived"],
                Status::Archive,
                CloseReason::Completed,
                None,
            ),
            (
                "not_planned",
                &[
                    "category:bug",
                    "closed:duplicate",
                    "duplicate-of:acme/widgets#7",
                ],
                Status::Completed,
                CloseReason::Duplicate,
                Some("acme/widgets#7"),
            ),
            (
                "not_planned",
                &["category:bug", "closed:obsolete", "status:verified"],
                Status::Verified,
                CloseReason::Obsolete,
                None,
            ),
        ];
        for (state_reason, labels, status, reason, duplicate_of) in cases {
            let transport = FakeTransport::with(vec![
                response(200, closed_issue(9, state_reason, labels)),
                response(200, json!([])),
            ]);
            let ticket = provider(transport).get("9").unwrap();
            assert_eq!(ticket.status, status, "{labels:?}");
            assert_eq!(ticket.close_reason, Some(reason), "{labels:?}");
            assert_eq!(ticket.duplicate_of.as_deref(), duplicate_of, "{labels:?}");
            assert_eq!(
                ticket.verified_at.as_deref(),
                (status == Status::Verified).then_some("2026-08-27T00:00:00Z"),
                "{labels:?}"
            );
            assert!(
                ticket.tags.iter().all(|tag| !tag.contains(':')),
                "provider labels never surface as tags: {:?}",
                ticket.tags
            );
        }
        // An open issue ignores stale closed-only labels and reads its open-only label.
        let mut open = issue(10, "open widget", "details");
        open["labels"] = json!([{"name":"status:verified"},{"name":"status:started"},{"name":"closed:obsolete"}]);
        let transport = FakeTransport::with(vec![response(200, open), response(200, json!([]))]);
        let ticket = provider(transport).get("10").unwrap();
        assert_eq!(ticket.status, Status::Started);
        assert_eq!(ticket.close_reason, None);
        assert_eq!(ticket.duplicate_of, None);
    }

    #[test]
    fn verifying_a_closed_issue_keeps_its_close_reason_and_labels_it_verified() {
        // The reported bug: moving a Works-as-designed ticket to Verified used to PATCH
        // without `state_reason` (GitHub then reset it to completed) and read back as
        // Completed because Verified had no representation.
        let before = closed_issue(
            42,
            "not_planned",
            &[
                "category:bug",
                "priority:high",
                "customer",
                "closed:works-as-designed",
            ],
        );
        let mut after = before.clone();
        after["labels"] = json!([
            {"name":"category:bug"},{"name":"priority:high"},{"name":"customer"},
            {"name":"closed:works-as-designed"},{"name":"status:verified"}
        ]);
        let transport = FakeTransport::with(vec![response(200, before), response(200, after)]);
        let ticket = provider(transport.clone())
            .update(
                "42",
                Timestamp::new("2026-08-28T00:00:00Z"),
                ProviderPatch {
                    status: Some(Status::Verified),
                    ..Default::default()
                },
            )
            .unwrap();
        let body = patch_body(&transport, 1);
        assert_eq!(body["state"], "closed");
        assert_eq!(body["state_reason"], "not_planned");
        assert_eq!(
            label_names(&body),
            [
                "category:bug",
                "closed:works-as-designed",
                "customer",
                "priority:high",
                "status:verified"
            ]
        );
        assert_eq!(ticket.status, Status::Verified);
        assert_eq!(ticket.close_reason, Some(CloseReason::WorksAsDesigned));
    }

    #[test]
    fn close_records_the_exact_reason_and_duplicate_target_while_keeping_tags() {
        let open = issue(42, "dup widget", "details");
        let mut closed = closed_issue(
            42,
            "not_planned",
            &[
                "category:bug",
                "priority:high",
                "customer",
                "closed:duplicate",
                "duplicate-of:@main/github-main:7",
            ],
        );
        closed["title"] = json!("dup widget");
        let transport = FakeTransport::with(vec![response(200, open), response(200, closed)]);
        let ticket = provider(transport.clone())
            .close(
                "42",
                Timestamp::new("2026-08-28T00:00:00Z"),
                CloseReason::Duplicate,
                Some("@main/github-main:7".into()),
            )
            .unwrap();
        let body = patch_body(&transport, 1);
        assert_eq!(body["state"], "closed");
        assert_eq!(body["state_reason"], "not_planned");
        assert_eq!(
            label_names(&body),
            [
                "category:bug",
                "closed:duplicate",
                "customer",
                "duplicate-of:@main/github-main:7",
                "priority:high"
            ]
        );
        assert_eq!(ticket.status, Status::Completed);
        assert_eq!(ticket.close_reason, Some(CloseReason::Duplicate));
        assert_eq!(ticket.duplicate_of.as_deref(), Some("@main/github-main:7"));
        assert_eq!(ticket.tags, ["customer"]);
    }

    #[test]
    fn close_verify_reopen_and_reclose_walk_the_status_transitions_without_leaking_labels() {
        // Transition matrix across the closed/open boundary: each PATCH must carry exactly
        // the labels and reason for its target state, and reopening must drop closed-only
        // labels so the next close starts clean.
        let base = ["category:bug", "priority:high", "customer"];
        let step = |state: &str, reason: &str, extra: &[&str]| {
            let labels = base.iter().chain(extra).copied().collect::<Vec<_>>();
            if state == "open" {
                let mut value = issue(42, "widget", "details");
                value["labels"] = json!(
                    labels
                        .iter()
                        .map(|name| json!({"name": name}))
                        .collect::<Vec<_>>()
                );
                value
            } else {
                closed_issue(42, reason, &labels)
            }
        };
        let transport = FakeTransport::with(vec![
            // 1. close as works-as-designed: GET current, PATCH
            response(200, step("open", "", &[])),
            response(
                200,
                step("closed", "not_planned", &["closed:works-as-designed"]),
            ),
            // 2. verify: GET, PATCH
            response(
                200,
                step("closed", "not_planned", &["closed:works-as-designed"]),
            ),
            response(
                200,
                step(
                    "closed",
                    "not_planned",
                    &["closed:works-as-designed", "status:verified"],
                ),
            ),
            // 3. reopen as started: GET, PATCH
            response(
                200,
                step(
                    "closed",
                    "not_planned",
                    &["closed:works-as-designed", "status:verified"],
                ),
            ),
            response(200, step("open", "", &["status:started"])),
            // 4. mark completed through the status patch: GET, PATCH
            response(200, step("open", "", &["status:started"])),
            response(200, step("closed", "completed", &[])),
            // 5. archive: GET, PATCH
            response(200, step("closed", "completed", &[])),
            response(200, step("closed", "completed", &["status:archived"])),
        ]);
        let provider = provider(transport.clone());
        let now = Timestamp::new("2026-08-28T00:00:00Z");
        let status_patch = |status: Status| ProviderPatch {
            status: Some(status),
            ..Default::default()
        };

        let closed = provider
            .close("42", now.clone(), CloseReason::WorksAsDesigned, None)
            .unwrap();
        assert_eq!(closed.close_reason, Some(CloseReason::WorksAsDesigned));
        let body = patch_body(&transport, 1);
        assert_eq!(body["state_reason"], "not_planned");
        assert!(label_names(&body).contains(&"closed:works-as-designed".to_string()));

        let verified = provider
            .update("42", now.clone(), status_patch(Status::Verified))
            .unwrap();
        assert_eq!(verified.status, Status::Verified);
        assert_eq!(verified.close_reason, Some(CloseReason::WorksAsDesigned));
        let body = patch_body(&transport, 3);
        assert_eq!(body["state"], "closed");
        assert_eq!(body["state_reason"], "not_planned");
        assert_eq!(
            label_names(&body),
            [
                "category:bug",
                "closed:works-as-designed",
                "customer",
                "priority:high",
                "status:verified"
            ]
        );

        let reopened = provider
            .update("42", now.clone(), status_patch(Status::Started))
            .unwrap();
        assert_eq!(reopened.status, Status::Started);
        assert_eq!(reopened.close_reason, None);
        let body = patch_body(&transport, 5);
        assert_eq!(body["state"], "open");
        assert!(
            body.get("state_reason").is_none(),
            "reopen sends no state_reason"
        );
        assert_eq!(
            label_names(&body),
            [
                "category:bug",
                "customer",
                "priority:high",
                "status:started"
            ]
        );

        let completed = provider
            .update("42", now.clone(), status_patch(Status::Completed))
            .unwrap();
        assert_eq!(completed.status, Status::Completed);
        assert_eq!(completed.close_reason, Some(CloseReason::Completed));
        let body = patch_body(&transport, 7);
        assert_eq!(body["state"], "closed");
        assert_eq!(
            body["state_reason"], "completed",
            "a status close starts clean"
        );
        assert_eq!(
            label_names(&body),
            ["category:bug", "customer", "priority:high"]
        );

        let archived = provider
            .update("42", now, status_patch(Status::Archive))
            .unwrap();
        assert_eq!(archived.status, Status::Archive);
        let body = patch_body(&transport, 9);
        assert_eq!(body["state_reason"], "completed");
        assert_eq!(
            label_names(&body),
            [
                "category:bug",
                "customer",
                "priority:high",
                "status:archived"
            ]
        );
        assert_eq!(transport.requests.lock_or_recover().len(), 10);
    }

    #[test]
    fn paginates_filters_pull_requests_and_surfaces_rate_limits() {
        let mut first = response(
            200,
            json!([issue(1, "one", "") , {
                "number": 2, "title":"pr", "body":"", "state":"open", "state_reason":null,
                "html_url":"https://github.com/acme/widgets/pull/2", "created_at":"2026-08-26T00:00:00Z",
                "updated_at":"2026-08-26T00:00:00Z", "closed_at":null, "labels":[], "assignees":[],
                "pull_request": {"url":"https://api.test/pr/2"}
            }]),
        );
        first.headers.insert(
            "link".into(),
            "<https://api.test/repos/acme/widgets/issues?page2>; rel=\"next\"".into(),
        );
        let mut limited = response(403, json!({"message":"rate limit exceeded"}));
        limited
            .headers
            .insert("x-ratelimit-remaining".into(), "0".into());
        limited.headers.insert("retry-after".into(), "60".into());
        let transport = FakeTransport::with(vec![
            first,
            response(200, json!([issue(3, "three", "")])),
            limited,
        ]);
        let provider = provider(transport);
        let tickets = provider.query(&TicketQuery::default()).unwrap();
        assert_eq!(
            tickets
                .iter()
                .map(|ticket| ticket.native_id.as_str())
                .collect::<Vec<_>>(),
            ["1", "3"]
        );
        assert!(matches!(
            provider.get("9"),
            Err(ProviderError::RateLimited {
                retry_after_seconds: Some(60),
                ..
            })
        ));
    }

    #[test]
    fn live_read_state_coalesces_issue_walks_and_honors_rate_limit_cooldown() {
        let mut limited = response(403, json!({"message":"secondary rate limit exceeded"}));
        limited.headers.insert("retry-after".into(), "60".into());
        let transport = FakeTransport::with(vec![
            response(200, json!([issue(1, "one", "")])),
            response(201, issue(2, "two", "")),
            response(200, json!([issue(2, "two", "")])),
            limited,
            response(200, json!([issue(3, "three", "")])),
        ]);
        let mut provider = provider(transport.clone());
        provider.issues_cache = Some(Arc::new(Mutex::new(None)));
        let home = tempfile::tempdir().unwrap();
        provider.rate_limit = Some(GitHubRateLimitState::at(
            home.path(),
            &provider.config.api_base,
            provider.config.token.expose(),
        ));

        assert_eq!(provider.query(&TicketQuery::default()).unwrap().len(), 1);
        assert_eq!(provider.query(&TicketQuery::default()).unwrap().len(), 1);
        assert_eq!(transport.requests.lock_or_recover().len(), 1);
        provider
            .request(
                "POST",
                &provider.endpoint("issues"),
                Some(&json!({"title":"two"})),
            )
            .unwrap();
        assert_eq!(
            provider.query(&TicketQuery::default()).unwrap()[0].title,
            "two"
        );
        assert_eq!(transport.requests.lock_or_recover().len(), 3);
        *provider.issues_cache.as_ref().unwrap().lock_or_recover() = None;
        assert!(matches!(
            provider.query(&TicketQuery::default()),
            Err(ProviderError::RateLimited { .. })
        ));
        assert!(matches!(
            provider.query(&TicketQuery::default()),
            Err(ProviderError::RateLimited { .. })
        ));
        assert_eq!(transport.requests.lock_or_recover().len(), 4);
        provider.rate_limit = Some(GitHubRateLimitState::at(
            home.path(),
            "https://another-api.test",
            provider.config.token.expose(),
        ));
        assert_eq!(
            provider.query(&TicketQuery::default()).unwrap()[0].title,
            "three"
        );
        assert_eq!(transport.requests.lock_or_recover().len(), 5);
    }

    #[test]
    fn hs2_4ehxxd_one_connection_cools_another_with_the_same_host_and_token() {
        let home = tempfile::tempdir().unwrap();
        let limited_transport =
            FakeTransport::with(vec![response(429, json!({"message":"rate limited"}))]);
        let mut first = provider(limited_transport.clone());
        first.config.connection_id = "github-one".into();
        first.rate_limit = Some(GitHubRateLimitState::at(
            home.path(),
            &first.config.api_base,
            first.config.token.expose(),
        ));
        assert!(matches!(
            first.query(&TicketQuery::default()),
            Err(ProviderError::RateLimited { .. })
        ));

        let blocked_transport = FakeTransport::with(vec![response(200, json!([]))]);
        let mut second = provider(blocked_transport.clone());
        second.config.connection_id = "github-two".into();
        second.rate_limit = Some(GitHubRateLimitState::at(
            home.path(),
            &second.config.api_base,
            second.config.token.expose(),
        ));
        assert!(matches!(
            second.query(&TicketQuery::default()),
            Err(ProviderError::RateLimited { .. })
        ));
        assert!(blocked_transport.requests.lock_or_recover().is_empty());

        let independent_transport = FakeTransport::with(vec![response(200, json!([]))]);
        let mut independent = provider(independent_transport.clone());
        independent.config.token = SecretString::from("token-b");
        independent.rate_limit = Some(GitHubRateLimitState::at(
            home.path(),
            &independent.config.api_base,
            independent.config.token.expose(),
        ));
        assert!(
            independent
                .query(&TicketQuery::default())
                .unwrap()
                .is_empty()
        );
        assert_eq!(independent_transport.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn live_snapshot_merges_incremental_pages_and_bounds_sustained_reads() {
        let mut first = response(200, json!([issue(1, "one", "")]));
        first
            .headers
            .insert("date".into(), "Wed, 26 Aug 2026 00:10:00 GMT".into());
        first.headers.insert(
            "link".into(),
            "<https://api.test/repos/acme/widgets/issues?page=2>; rel=\"next\"".into(),
        );
        let changed = json!({
            "number": 1, "title": "one edited", "body": "", "state": "open",
            "state_reason": null, "html_url": "https://github.com/acme/widgets/issues/1",
            "created_at": "2026-08-26T00:00:00Z", "updated_at": "2026-08-26T00:11:00Z",
            "closed_at": null, "labels": [], "assignees": [], "pull_request": null
        });
        let mut added = issue(3, "three", "");
        added["updated_at"] = "2026-08-26T00:11:00Z".into();
        let transport = FakeTransport::with(vec![
            first,
            response(200, json!([issue(2, "two", "")])),
            response(200, json!([changed, added])),
            response(200, json!([])),
        ]);
        let mut provider = provider(transport.clone());
        provider.issues_cache = Some(Arc::new(Mutex::new(None)));
        let titles = |provider: &GitHubProvider| {
            provider
                .query(&TicketQuery::default())
                .unwrap()
                .into_iter()
                .map(|ticket| ticket.title)
                .collect::<Vec<_>>()
        };

        assert_eq!(titles(&provider), ["one", "two"]);
        assert_eq!(titles(&provider), ["one", "two"]);
        assert_eq!(transport.requests.lock_or_recover().len(), 2);

        provider
            .issues_cache
            .as_ref()
            .unwrap()
            .lock_or_recover()
            .as_mut()
            .unwrap()
            .checked_at = Instant::now() - ISSUE_LIST_CACHE_TTL;
        assert_eq!(titles(&provider), ["one edited", "two", "three"]);
        assert_eq!(titles(&provider), ["one edited", "two", "three"]);
        let requests = transport.requests.lock_or_recover();
        assert_eq!(
            requests.len(),
            3,
            "one incremental request replaces a full two-page walk"
        );
        assert!(requests[2].1.contains("since=2026-08-26T00:09:59Z"));
        drop(requests);

        provider
            .issues_cache
            .as_ref()
            .unwrap()
            .lock_or_recover()
            .as_mut()
            .unwrap()
            .checked_at = Instant::now() - ISSUE_LIST_CACHE_TTL;
        assert_eq!(titles(&provider), ["one edited", "two", "three"]);
        assert_eq!(transport.requests.lock_or_recover().len(), 4);
    }

    #[test]
    fn live_snapshot_reconciles_external_deletions_and_invalidates_after_writes() {
        let transport = FakeTransport::with(vec![
            response(200, json!([issue(1, "one", ""), issue(2, "two", "")])),
            response(200, json!([])),
            response(200, json!([issue(2, "two", "")])),
            response(201, issue(3, "three", "")),
            response(200, json!([issue(2, "two", ""), issue(3, "three", "")])),
        ]);
        let mut provider = provider(transport.clone());
        provider.issues_cache = Some(Arc::new(Mutex::new(None)));
        let ids = |provider: &GitHubProvider| {
            provider
                .query(&TicketQuery::default())
                .unwrap()
                .into_iter()
                .map(|ticket| ticket.native_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&provider), ["1", "2"]);
        {
            let mut cache = provider.issues_cache.as_ref().unwrap().lock_or_recover();
            cache.as_mut().unwrap().checked_at = Instant::now() - ISSUE_LIST_CACHE_TTL;
        }
        assert_eq!(
            ids(&provider),
            ["1", "2"],
            "incremental reads cannot see deletions"
        );
        {
            let mut cache = provider.issues_cache.as_ref().unwrap().lock_or_recover();
            cache.as_mut().unwrap().full_scan_at =
                Instant::now() - ISSUE_LIST_FULL_REFRESH_INTERVAL;
            cache.as_mut().unwrap().checked_at = Instant::now() - ISSUE_LIST_CACHE_TTL;
        }
        assert_eq!(ids(&provider), ["2"]);
        assert!(!transport.requests.lock_or_recover()[2].1.contains("since="));

        provider
            .request(
                "POST",
                &provider.endpoint("issues"),
                Some(&json!({"title":"three"})),
            )
            .unwrap();
        assert_eq!(ids(&provider), ["2", "3"]);
        assert_eq!(transport.requests.lock_or_recover().len(), 5);
    }

    #[test]
    fn live_snapshot_keeps_old_data_when_an_incremental_page_is_rate_limited() {
        let mut first_incremental = response(200, json!([issue(1, "one edited", "")]));
        first_incremental.headers.insert(
            "link".into(),
            "<https://api.test/repos/acme/widgets/issues?page=2>; rel=\"next\"".into(),
        );
        let mut limited = response(429, json!({"message":"rate limited"}));
        limited.headers.insert("retry-after".into(), "60".into());
        let transport = FakeTransport::with(vec![
            response(200, json!([issue(1, "one", "")])),
            first_incremental,
            limited,
            response(
                200,
                json!([issue(1, "one edited", ""), issue(2, "two", "")]),
            ),
        ]);
        let mut provider = provider(transport.clone());
        provider.issues_cache = Some(Arc::new(Mutex::new(None)));
        let home = tempfile::tempdir().unwrap();
        provider.rate_limit = Some(GitHubRateLimitState::at(
            home.path(),
            &provider.config.api_base,
            provider.config.token.expose(),
        ));
        assert_eq!(provider.query(&TicketQuery::default()).unwrap().len(), 1);
        provider
            .issues_cache
            .as_ref()
            .unwrap()
            .lock_or_recover()
            .as_mut()
            .unwrap()
            .checked_at = Instant::now() - ISSUE_LIST_CACHE_TTL;
        assert!(matches!(
            provider.query(&TicketQuery::default()),
            Err(ProviderError::RateLimited { .. })
        ));
        assert_eq!(
            provider
                .issues_cache
                .as_ref()
                .unwrap()
                .lock_or_recover()
                .as_ref()
                .unwrap()
                .issues[0]
                .title,
            "one"
        );
        assert!(matches!(
            provider.query(&TicketQuery::default()),
            Err(ProviderError::RateLimited { .. })
        ));
        assert_eq!(transport.requests.lock_or_recover().len(), 3);
        provider.rate_limit = Some(GitHubRateLimitState::at(
            home.path(),
            "https://another-api.test",
            provider.config.token.expose(),
        ));
        let refreshed = provider.query(&TicketQuery::default()).unwrap();
        assert_eq!(refreshed.len(), 2);
        assert_eq!(refreshed[0].title, "one edited");
        assert_eq!(transport.requests.lock_or_recover().len(), 4);
    }

    #[test]
    fn live_snapshot_refills_after_an_empty_first_scan() {
        let mut empty = response(200, json!([]));
        empty
            .headers
            .insert("date".into(), "Wed, 26 Aug 2026 00:10:00 GMT".into());
        let mut added = issue(1, "first issue", "");
        added["updated_at"] = "2026-08-26T00:11:00Z".into();
        let transport = FakeTransport::with(vec![empty, response(200, json!([added]))]);
        let mut provider = provider(transport.clone());
        provider.issues_cache = Some(Arc::new(Mutex::new(None)));
        assert!(provider.query(&TicketQuery::default()).unwrap().is_empty());
        provider
            .issues_cache
            .as_ref()
            .unwrap()
            .lock_or_recover()
            .as_mut()
            .unwrap()
            .checked_at = Instant::now() - ISSUE_LIST_CACHE_TTL;
        let tickets = provider.query(&TicketQuery::default()).unwrap();
        assert_eq!(tickets[0].title, "first issue");
        assert_eq!(transport.requests.lock_or_recover().len(), 2);
        assert!(
            transport.requests.lock_or_recover()[1]
                .1
                .contains("since=2026-08-26T00:09:59Z")
        );
    }

    #[test]
    fn native_page_returns_the_remote_cursor_without_materializing_following_pages() {
        let mut first = response(200, json!([issue(1, "one", "")]));
        first.headers.insert(
            "link".into(),
            "<https://api.test/repos/acme/widgets/issues?page2>; rel=\"next\"".into(),
        );
        let transport = FakeTransport::with(vec![first]);
        let provider = provider(transport.clone());
        assert!(
            provider
                .query_page(
                    &TicketQuery::default(),
                    Some("https://evil.test/issues?page=2"),
                    100
                )
                .is_err()
        );
        let page = provider
            .query_page(&TicketQuery::default(), None, 100)
            .unwrap();
        assert_eq!(
            page.items
                .iter()
                .map(|ticket| ticket.native_id.as_str())
                .collect::<Vec<_>>(),
            ["1"]
        );
        assert_eq!(
            page.next_cursor.as_deref(),
            Some("https://api.test/repos/acme/widgets/issues?page2")
        );
        assert_eq!(transport.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn hs2_zxrwep_text_search_matches_literal_substrings_in_list_and_page() {
        let transport = FakeTransport::with(vec![
            response(
                200,
                json!([
                    issue(1, "Broken parser", "fails on import"),
                    issue(2, "Healthy parser", "handles imports")
                ]),
            ),
            response(
                200,
                json!([
                    issue(1, "Broken parser", "fails on import"),
                    issue(2, "Healthy parser", "handles imports")
                ]),
            ),
        ]);
        let provider = provider(transport);
        let query = TicketQuery {
            text: Some("oken PAR".into()),
            ..TicketQuery::default()
        };
        let matches = provider.query(&query).unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].native_id, "1");
        for text in ["import", "ustom", "widgets#1", "  "] {
            assert!(provider_text_matches(&matches[0], Some(text)), "{text}");
        }
        for text in [
            "bro par",
            "parser fails",
            "widgets #1",
            "missing",
            "東京",
            "!",
        ] {
            assert!(!provider_text_matches(&matches[0], Some(text)), "{text}");
        }
        let page = provider.query_page(&query, None, 100).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].native_id, "1");
    }

    /// HS2-CCCC4S: answers in order; `Err` stands for a request that was sent and lost.
    struct LossyTransport {
        answers: Mutex<VecDeque<Result<HttpResponse, String>>>,
        posts: Mutex<usize>,
    }

    impl GitHubTransport for LossyTransport {
        fn request(
            &self,
            method: &str,
            _: &str,
            _: &[(&str, String)],
            _: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            if method == "POST" {
                *self.posts.lock_or_recover() += 1;
            }
            self.answers
                .lock_or_recover()
                .pop_front()
                .unwrap_or_else(|| Err("unexpected request".into()))
        }
    }

    /// HS2-CCCC4S: GitHub applies a transfer's create but the answer is lost. A retry with the
    /// same operation id, within the issue list's cache time, finds the issue the lost create
    /// made instead of creating a second one, although a board read had warmed the cache.
    #[test]
    fn hs2_cccc4s_a_retry_after_a_lost_create_answer_finds_the_issue() {
        let marker_body = r#"body

<!-- hotsheet-transfer {"operation":"op-1","source":"git:ABC"} -->"#;
        let transport = Arc::new(LossyTransport {
            answers: Mutex::new(
                vec![
                    // A board read warms the cache.
                    Ok(response(200, json!([]))),
                    // The create looks the operation up, then POSTs; GitHub creates #7, but the
                    // connection resets before the answer arrives.
                    Ok(response(200, json!([]))),
                    Err("connection reset by peer".into()),
                    // The retry's lookup reads GitHub again and finds #7.
                    Ok(response(200, json!([issue(7, "copied", marker_body)]))),
                ]
                .into(),
            ),
            posts: Mutex::new(0),
        });
        let mut provider = provider(transport.clone());
        provider.issues_cache = Some(Arc::new(Mutex::new(None)));
        assert!(provider.query(&TicketQuery::default()).unwrap().is_empty());
        let draft = ProviderDraft {
            group: None,
            title: "copied".into(),
            category: "task".into(),
            priority: Priority::Default,
            status: hotsheet_model::Status::NotStarted,
            details: "body".into(),
            tags: vec![],
            up_next: false,
            blocked_by: vec![],
            transfer: Some(hotsheet_ticketing::TransferProvenance {
                operation_id: "op-1".into(),
                source: hotsheet_ticketing::TicketRef {
                    connection_id: "git".into(),
                    native_id: "ABC".into(),
                },
            }),
            created_by: None,
            due_on: None,
            milestone: None,
        };
        let context = || MutationContext {
            now: Timestamp::new("2026-08-26T00:00:00Z"),
            generated_id: hotsheet_model::Ulid::new(),
        };
        assert!(matches!(
            provider.create(context(), draft.clone()),
            Err(ProviderError::Unavailable { .. })
        ));
        let retry = provider.create(context(), draft).unwrap();
        assert_eq!(retry.native_id, "7");
        assert_eq!(retry.transferred_from.as_deref(), Some("git:ABC"));
        assert_eq!(
            *transport.posts.lock_or_recover(),
            1,
            "no second issue was created"
        );
        assert!(
            provider
                .issues_cache
                .as_ref()
                .unwrap()
                .lock_or_recover()
                .is_none(),
            "the lost write dropped the cached list"
        );
    }

    #[test]
    fn transfer_create_records_native_marker_and_retry_resolves_existing() {
        let marker_body = r#"body

<!-- hotsheet-transfer {"operation":"op-1","source":"git:ABC"} -->"#;
        let transport = FakeTransport::with(vec![
            response(200, json!([])),
            response(201, issue(7, "copied", marker_body)),
            response(200, json!([issue(7, "copied", marker_body)])),
        ]);
        let provider = provider(transport.clone());
        let draft = ProviderDraft {
            group: None,
            title: "copied".into(),
            category: "task".into(),
            priority: Priority::Default,
            status: hotsheet_model::Status::NotStarted,
            details: "body".into(),
            tags: vec![],
            up_next: false,
            blocked_by: vec![],
            transfer: Some(hotsheet_ticketing::TransferProvenance {
                operation_id: "op-1".into(),
                source: hotsheet_ticketing::TicketRef {
                    connection_id: "git".into(),
                    native_id: "ABC".into(),
                },
            }),
            created_by: None,
            due_on: None,
            milestone: None,
        };
        let created = provider
            .create(
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:00:00Z"),
                    generated_id: hotsheet_model::Ulid::new(),
                },
                draft.clone(),
            )
            .unwrap();
        let retry = provider
            .create(
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:01:00Z"),
                    generated_id: hotsheet_model::Ulid::new(),
                },
                draft,
            )
            .unwrap();
        assert_eq!(created.native_id, retry.native_id);
        assert_eq!(created.transferred_from.as_deref(), Some("git:ABC"));
        assert_eq!(
            transport
                .requests
                .lock_or_recover()
                .iter()
                .filter(|request| request.0 == "POST")
                .count(),
            1
        );
    }

    #[test]
    fn stale_concurrency_token_conflicts_before_remote_update() {
        let transport =
            FakeTransport::with(vec![response(200, issue(42, "changed elsewhere", "body"))]);
        let error = provider(transport.clone())
            .update(
                "42",
                Timestamp::new("2026-08-26T01:00:00Z"),
                ProviderPatch {
                    expected_token: Some("older-token".into()),
                    title: Some("my update".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(error, ProviderError::Conflict { .. }));
        assert_eq!(transport.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn blocked_reason_updates_are_explicitly_unsupported() {
        let transport = FakeTransport::with(vec![]);
        let provider = provider(transport.clone());
        for blocked_reason in [Some(Some("waiting".into())), Some(None)] {
            assert!(matches!(
                provider.update(
                    "42",
                    Timestamp::new("2026-08-26T01:00:00Z"),
                    ProviderPatch {
                        blocked_reason,
                        ..Default::default()
                    },
                ),
                Err(ProviderError::Unsupported {
                    capability: "blocked_reason",
                    ..
                })
            ));
        }
        assert!(transport.requests.lock_or_recover().is_empty());
    }

    #[test]
    fn hs2_a820c1_milestone_and_due_date_writes_are_refused_before_any_request() {
        let transport = FakeTransport::with(vec![]);
        let provider = provider(transport.clone());
        let capabilities = provider.descriptor().capabilities;
        assert!(!capabilities.milestones && !capabilities.due_dates);
        for (patch, capability) in [
            (
                ProviderPatch {
                    milestone: Some(Some("7K3M9P2QXA".into())),
                    ..Default::default()
                },
                "milestones",
            ),
            (
                ProviderPatch {
                    milestone: Some(None),
                    ..Default::default()
                },
                "milestones",
            ),
            (
                ProviderPatch {
                    due_on: Some(Some("2026-12-04".into())),
                    ..Default::default()
                },
                "due_dates",
            ),
        ] {
            let result = provider.update("42", Timestamp::new("2026-11-01T00:00:00Z"), patch);
            assert!(
                matches!(&result, Err(ProviderError::Unsupported { capability: c, .. }) if *c == capability),
                "{capability}"
            );
        }
        assert!(transport.requests.lock_or_recover().is_empty());
    }

    #[test]
    fn hs2_pdshnn_group_writes_are_explicitly_unsupported() {
        let transport = FakeTransport::with(vec![]);
        let provider = provider(transport.clone());
        assert!(!provider.descriptor().capabilities.groups);
        assert!(provider.group_directory().is_err());
        for group in [Some(Some("Sprint".into())), Some(None)] {
            assert!(matches!(
                provider.update(
                    "42",
                    Timestamp::new("2026-08-26T01:00:00Z"),
                    ProviderPatch {
                        group,
                        ..Default::default()
                    },
                ),
                Err(ProviderError::Unsupported {
                    capability: "groups",
                    ..
                })
            ));
        }
        assert!(transport.requests.lock_or_recover().is_empty());
    }

    #[test]
    fn webhook_is_an_invalidation_reference_not_a_mirrored_ticket() {
        let event = parse_webhook(
            "issue_comment",
            br#"{"action":"created","issue":{"number":77},"repository":{"full_name":"synthetic/issues"},"comment":{"body":"remote"}}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(event.native_id, "77");
        assert_eq!(event.action, "created");
        assert_eq!(event.repository, "synthetic/issues");
        assert!(parse_webhook("push", br#"{}"#).unwrap().is_none());
        assert!(parse_webhook(
            "issue_comment",
            br#"{"issue":{"number":8,"pull_request":{"url":"https://github.test/pr/8"}},"repository":{"full_name":"synthetic/issues"}}"#,
        ).unwrap().is_none());
    }

    #[test]
    fn hs2_sgq183_verifies_signed_webhook_bytes_and_repository_binding() {
        let signature = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
        assert!(verify_webhook_signature(
            b"It's a Secret to Everybody",
            b"Hello, World!",
            signature,
        ));
        assert!(!verify_webhook_signature(
            b"It's a Secret to Everybody",
            b"Hello, world!",
            signature,
        ));
        assert!(!verify_webhook_signature(b"", b"Hello, World!", signature));
        assert!(!verify_webhook_signature(
            b"It's a Secret to Everybody",
            b"Hello, World!",
            "sha256=invalid",
        ));
        assert!(parse_webhook("issues", br#"{"issue":{"number":7}}"#).is_err());
    }

    #[test]
    #[ignore = "creates and closes a real GitHub issue; set HOTSHEET_GITHUB_LIVE_REPO and store github-live in the OS keychain (or set HOTSHEET_GITHUB_LIVE_TOKEN)"]
    fn github_live_crud_against_dedicated_test_repository() {
        let repository = std::env::var("HOTSHEET_GITHUB_LIVE_REPO").expect("live repository");
        let token = crate::live_credentials::github_live_token();
        let mut config = GitHubConfig::new("github-live", repository, token);
        if let Ok(base) = std::env::var("HOTSHEET_GITHUB_LIVE_API_BASE") {
            config.api_base = base;
        }
        let provider = GitHubProvider::live(config);
        let created = provider
            .create(
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:00:00Z"),
                    generated_id: hotsheet_model::Ulid::new(),
                },
                ProviderDraft {
group: None,
                    title: format!("Hot Sheet provider live test {}", hotsheet_model::Ulid::new()),
                    category: "test".into(),
                    priority: Priority::Default,
                    status: hotsheet_model::Status::NotStarted,
                    details: "Created by an opt-in Hot Sheet provider validation; this issue will be closed automatically.".into(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        let read = provider.get(&created.native_id).unwrap();
        assert_eq!(read.native_id, created.native_id);
        // HS2-5YNASC: the confidence trailer round-trips through real GitHub comments.
        let commented = provider
            .add_note_with_metadata(
                &created.native_id,
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:01:00Z"),
                    generated_id: hotsheet_model::Ulid::new(),
                },
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: false,
                    human_edited: false,
                    summary: None,
                    confidence: Some(hotsheet_model::Confidence::new(77).unwrap()),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "Hot Sheet live comment validation".into(),
            )
            .unwrap();
        let note = commented.notes.last().unwrap();
        assert_eq!(note.text, "Hot Sheet live comment validation");
        assert_eq!(note.confidence, Some(77));
        let closed = provider
            .close(
                &created.native_id,
                Timestamp::new("2026-08-26T00:02:00Z"),
                CloseReason::Completed,
                None,
            )
            .unwrap();
        assert_eq!(closed.close_reason, Some(CloseReason::Completed));
        // HS2-7D9BPK: the reopen-history bound against real issue events. Closed with the
        // scored comment above, the score is current; reopen and re-close with no new score
        // and it is gone; a score written after the reopen is reported.
        assert_eq!(
            provider.get(&created.native_id).unwrap().latest_confidence,
            Some(77)
        );
        let second = std::time::Duration::from_millis(1100); // GitHub timestamps are whole seconds
        let status = |status| ProviderPatch {
            status: Some(status),
            ..Default::default()
        };
        std::thread::sleep(second);
        provider
            .update(
                &created.native_id,
                Timestamp::new("2026-08-26T00:03:00Z"),
                status(hotsheet_model::Status::NotStarted),
            )
            .unwrap();
        std::thread::sleep(second);
        provider
            .close(
                &created.native_id,
                Timestamp::new("2026-08-26T00:04:00Z"),
                CloseReason::Completed,
                None,
            )
            .unwrap();
        assert_eq!(
            provider.get(&created.native_id).unwrap().latest_confidence,
            None,
            "a reopen discards the earlier cycle's score"
        );
        let rescored = provider
            .add_note_with_metadata(
                &created.native_id,
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:05:00Z"),
                    generated_id: hotsheet_model::Ulid::new(),
                },
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: false,
                    human_edited: false,
                    summary: None,
                    confidence: Some(hotsheet_model::Confidence::new(88).unwrap()),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "Hot Sheet live re-completion validation".into(),
            )
            .unwrap();
        assert_eq!(rescored.latest_confidence, Some(88));
    }

    // ---- Attachments through an assets repository (HS2-HSA64D) ----

    fn assets_provider(transport: Arc<dyn GitHubTransport>) -> GitHubProvider {
        let mut config = GitHubConfig::new("github-main", "acme/widgets", "test-token")
            .with_attachments(GitHubAttachmentRepository::new("acme/assets", None, None).unwrap());
        config.api_base = "https://api.test".into();
        GitHubProvider::new(config, transport)
    }

    fn evidence(id: &str, filename: &str) -> ApiAttachment {
        ApiAttachment {
            id: id.into(),
            filename: filename.into(),
            created_at: "2026-10-01T00:00:00Z".into(),
            batch_id: Some("batch-1".into()),
            batch_label: Some("Repro".into()),
            actor: Some(hotsheet_model::AttachmentActor {
                identity: None,
                display_name: None,
                role: hotsheet_model::AttachmentActorRole::Human,
            }),
            purpose: Some(hotsheet_model::AttachmentPurpose::ProblemEvidence),
            crop: None,
            annotations: vec![],
            revision: None,
        }
    }

    const ATTACHMENT_ID: &str = "01K6ATTACHMENT0000000000AB";

    fn content_file(path: &str) -> Value {
        json!({
            "path": path,
            "sha": "blobsha1",
            "html_url": format!("https://ghe.test/acme/assets/blob/main/{path}"),
        })
    }

    fn uploaded_comment(id: u64, attachment_id: &str, filename: &str) -> Value {
        let marker = AttachmentMarker {
            filename: filename.into(),
            path: format!("hotsheet-attachments/{attachment_id}-{filename}"),
            repository: "acme/assets".into(),
            branch: "main".into(),
            sha: Some("blobsha1".into()),
            rendition_sha: None,
            rendition_path: None,
            crop: None,
            annotations: vec![],
            batch_id: Some("batch-1".into()),
            batch_label: Some("Repro".into()),
            actor: None,
            purpose: Some(hotsheet_model::AttachmentPurpose::ProblemEvidence),
        };
        json!({
            "id": id,
            "body": github_attachments::compose_comment(attachment_id, "https://x/y", &marker),
            "created_at": "2026-10-01T00:00:05Z",
        })
    }

    #[test]
    fn github_attachment_detail_read_cost_scales_with_manifest_count() {
        for count in [1_usize, 10, 100] {
            let comments = (0..count)
                .map(|index| {
                    uploaded_comment(
                        index as u64 + 1,
                        &format!("01K6ATTACHMENT{index:010}"),
                        "proof.png",
                    )
                })
                .collect::<Vec<_>>();
            let mut responses = vec![response(200, issue(42, "broken widget", "details"))];
            responses.push(response(200, json!(comments)));
            if count == 100 {
                responses.push(response(200, json!([])));
            }
            responses.extend((0..count).map(|_| response(404, json!({"message":"Not Found"}))));
            let inner = FakeTransport::with(responses);
            let github = assets_provider(Arc::new(DelayedTransport {
                inner: inner.clone(),
                read_delay: Duration::from_millis(2),
                write_delay: Duration::ZERO,
            }));
            let started = std::time::Instant::now();
            let ticket = github.get("42").unwrap();
            let elapsed = started.elapsed();
            assert_eq!(ticket.attachments.len(), count);
            let requests = inner.requests.lock_or_recover();
            assert_eq!(requests.len(), count + if count == 100 { 3 } else { 2 });
            assert_eq!(
                requests
                    .iter()
                    .filter(|(_, url, _, _)| url.contains("/.hotsheet-markers/"))
                    .count(),
                count
            );
            eprintln!(
                "GitHub detail read: {count} attachments, {} requests, {elapsed:?} with 2ms/request",
                requests.len()
            );
        }
    }

    #[test]
    fn github_detail_batches_exact_manifest_paths_and_keeps_legacy_comments() {
        for count in [1_usize, 10, 100] {
            let comments = (0..count)
                .map(|index| {
                    uploaded_comment(
                        index as u64 + 1,
                        &format!("01K6ATTACHMENT{index:010}"),
                        "proof.png",
                    )
                })
                .collect::<Vec<_>>();
            let mut responses = vec![response(200, issue(42, "broken widget", "details"))];
            responses.push(response(200, json!(comments)));
            if count == 100 {
                responses.push(response(200, json!([])));
            }
            for chunk in (0..count).collect::<Vec<_>>().chunks(25) {
                let entries = chunk
                    .iter()
                    .enumerate()
                    .map(|(index, _)| (format!("m{index}"), Value::Null))
                    .collect::<serde_json::Map<_, _>>();
                responses.push(response(200, json!({"data":{"repository":entries}})));
            }
            let inner = FakeTransport::with(responses);
            let github = assets_provider(Arc::new(BatchTransport(inner.clone())));
            let ticket = github.get("42").unwrap();
            assert_eq!(ticket.attachments.len(), count);
            let requests = inner.requests.lock_or_recover();
            assert_eq!(requests.len(), if count == 100 { 7 } else { 3 });
            let batches = requests
                .iter()
                .filter(|(method, url, _, _)| method == "POST" && url.ends_with("/graphql"))
                .collect::<Vec<_>>();
            assert_eq!(batches.len(), count.div_ceil(25));
            assert!(
                requests
                    .iter()
                    .all(|(_, url, _, _)| !url.contains("/contents/"))
            );
            for (chunk_index, request) in batches.iter().enumerate() {
                let query = request.3.as_ref().unwrap()["query"].as_str().unwrap();
                for index in chunk_index * 25..((chunk_index + 1) * 25).min(count) {
                    assert!(query.contains(&format!("01K6ATTACHMENT{index:010}.json")));
                }
            }
        }
    }

    #[test]
    fn github_detail_batch_uses_manifest_winner_and_rest_fallback_for_partial_result() {
        let stale = uploaded_comment(9, ATTACHMENT_ID, "proof.png");
        let stale_body = stale["body"].as_str().unwrap();
        let (id, mut marker) = github_attachments::parse_comment(stale_body).unwrap();
        marker.batch_label = Some("winning revision".into());
        let winner = github_attachments::compose_comment(&id, "https://x/y", &marker);
        let manifest = AttachmentRevisionManifest {
            base_comment_revision: attachment_comment_revision(stale_body),
            body: winner.clone(),
        };
        let inner = FakeTransport::with(vec![
            response(200, issue(42, "broken widget", "details")),
            response(200, json!([stale])),
            response(
                200,
                json!({"data":{"repository":{"m0":{"text":serde_json::to_string(&manifest).unwrap(),"isTruncated":false}}}}),
            ),
        ]);
        let ticket = assets_provider(Arc::new(BatchTransport(inner.clone())))
            .get("42")
            .unwrap();
        assert_eq!(
            ticket.attachments[0].revision,
            Some(attachment_comment_revision(&winner))
        );
        assert_eq!(inner.requests.lock_or_recover().len(), 3);

        let inner = FakeTransport::with(vec![
            response(200, issue(42, "broken widget", "details")),
            response(
                200,
                json!([uploaded_comment(9, ATTACHMENT_ID, "proof.png")]),
            ),
            response(
                200,
                json!({"data":{"repository":{"m0":{"text":"{}","isTruncated":true}}}}),
            ),
            response(
                200,
                json!({"path":"manifest","sha":"sha1","content":BASE64.encode(serde_json::to_vec(&manifest).unwrap())}),
            ),
        ]);
        let ticket = assets_provider(Arc::new(BatchTransport(inner.clone())))
            .get("42")
            .unwrap();
        assert_eq!(
            ticket.attachments[0].revision,
            Some(attachment_comment_revision(&winner))
        );
        assert_eq!(inner.requests.lock_or_recover().len(), 4);
    }

    #[test]
    fn github_detail_batch_refills_after_legacy_read_and_falls_back_on_graphql_errors() {
        let stale = uploaded_comment(9, ATTACHMENT_ID, "proof.png");
        let stale_body = stale["body"].as_str().unwrap();
        let (id, mut marker) = github_attachments::parse_comment(stale_body).unwrap();
        marker.batch_label = Some("winning revision".into());
        let winner = github_attachments::compose_comment(&id, "https://x/y", &marker);
        let manifest = AttachmentRevisionManifest {
            base_comment_revision: attachment_comment_revision(stale_body),
            body: winner.clone(),
        };
        let comment_page = json!([stale]);
        let inner = FakeTransport::with(vec![
            response(200, issue(42, "broken widget", "details")),
            response(200, comment_page.clone()),
            response(200, json!({"data":{"repository":{"m0":null}}})),
            response(200, issue(42, "broken widget", "details")),
            response(200, comment_page.clone()),
            response(
                200,
                json!({"data":{"repository":{"m0":{"text":serde_json::to_string(&manifest).unwrap(),"isTruncated":false}}}}),
            ),
            response(200, issue(42, "broken widget", "details")),
            response(200, comment_page),
            response(
                200,
                json!({"data":{"repository":{"m0":null}},"errors":[{"message":"partial result"}]}),
            ),
            response(
                200,
                json!({"path":"manifest","sha":"sha1","content":BASE64.encode(serde_json::to_vec(&manifest).unwrap())}),
            ),
        ]);
        let github = assets_provider(Arc::new(BatchTransport(inner.clone())));
        let legacy = github.get("42").unwrap();
        let recovered = github.get("42").unwrap();
        let fallback = github.get("42").unwrap();
        let winning_revision = Some(attachment_comment_revision(&winner));
        assert_ne!(legacy.attachments[0].revision, winning_revision);
        assert_eq!(recovered.attachments[0].revision, winning_revision);
        assert_eq!(fallback.attachments[0].revision, winning_revision);
        assert_eq!(inner.requests.lock_or_recover().len(), 10);
    }

    #[test]
    fn github_enterprise_manifest_batch_uses_its_graphql_endpoint() {
        let inner = FakeTransport::with(vec![
            response(200, issue(42, "broken widget", "details")),
            response(
                200,
                json!([uploaded_comment(9, ATTACHMENT_ID, "proof.png")]),
            ),
            response(200, json!({"data":{"repository":{"m0":null}}})),
        ]);
        let mut github = assets_provider(Arc::new(BatchTransport(inner.clone())));
        github.config.api_base = "https://ghe.test/api/v3".into();
        github.get("42").unwrap();
        let requests = inner.requests.lock_or_recover();
        assert_eq!(requests[2].1, "https://ghe.test/api/graphql");
    }

    struct CropTransport {
        state: Mutex<CropState>,
        manifest_gate: Mutex<Option<Arc<std::sync::Barrier>>>,
    }

    struct CropState {
        comment: String,
        blobs: HashMap<String, Vec<u8>>,
        files: HashMap<String, String>,
        fail_patch_once: bool,
        uploads: usize,
    }

    impl CropTransport {
        fn new(original: Vec<u8>) -> Arc<Self> {
            let comment = uploaded_comment(9, ATTACHMENT_ID, "proof.png")["body"]
                .as_str()
                .unwrap()
                .to_owned();
            Arc::new(Self {
                state: Mutex::new(CropState {
                    comment,
                    blobs: HashMap::from([("blobsha1".into(), original)]),
                    files: HashMap::new(),
                    fail_patch_once: false,
                    uploads: 0,
                }),
                manifest_gate: Mutex::new(None),
            })
        }
    }

    impl GitHubTransport for CropTransport {
        fn request(
            &self,
            method: &str,
            url: &str,
            _: &[(&str, String)],
            body: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            if method == "PUT" && url.contains("/.hotsheet-markers/") {
                let gate = self.manifest_gate.lock_or_recover().clone();
                if let Some(gate) = gate {
                    gate.wait();
                }
            }
            let mut state = self.state.lock_or_recover();
            let result = if method == "GET" && url.ends_with("/issues/42") {
                issue(42, "broken widget", "details")
            } else if method == "GET" && url.contains("/issues/42/comments?") {
                json!([{"id":9,"body":state.comment,"created_at":"2026-10-01T00:00:05Z"}])
            } else if method == "GET" && url.contains("/git/blobs/") {
                let sha = url.rsplit('/').next().unwrap();
                json!({"content":BASE64.encode(state.blobs.get(sha).ok_or("missing blob")?)})
            } else if method == "PUT" && url.contains("/contents/") {
                let path = url.split("/contents/").nth(1).unwrap().to_owned();
                let expected = body.unwrap().get("sha").and_then(Value::as_str);
                if let Some(current) = state.files.get(&path) {
                    if expected != Some(current.as_str()) {
                        return Ok(response(409, json!({"message":"file changed"})));
                    }
                } else if expected.is_some() {
                    return Ok(response(409, json!({"message":"file missing"})));
                }
                let bytes = BASE64
                    .decode(body.unwrap()["content"].as_str().unwrap())
                    .unwrap();
                let sha = format!("{:x}", Sha256::digest(&bytes));
                state.blobs.insert(sha.clone(), bytes);
                state.files.insert(path.clone(), sha.clone());
                if !path.contains("/.hotsheet-markers/") && !path.starts_with(".hotsheet-markers/")
                {
                    state.uploads += 1;
                }
                json!({"content":{"path":path,"sha":sha}})
            } else if method == "GET" && url.contains("/contents/") {
                let path = url
                    .split("/contents/")
                    .nth(1)
                    .unwrap()
                    .split('?')
                    .next()
                    .unwrap();
                let Some(sha) = state.files.get(path) else {
                    return Ok(response(404, json!({"message":"Not Found"})));
                };
                json!({"path":path,"sha":sha,"content":BASE64.encode(state.blobs.get(sha).ok_or("missing blob")?)})
            } else if method == "PATCH" && url.ends_with("/issues/comments/9") {
                if state.fail_patch_once {
                    state.fail_patch_once = false;
                    return Err("comment update interrupted".into());
                }
                state.comment = body.unwrap()["body"].as_str().unwrap().into();
                json!({"id":9})
            } else {
                return Err(format!("unexpected request {method} {url}"));
            };
            Ok(response(200, result))
        }
    }

    fn crop_fixture() -> Vec<u8> {
        use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
        let image = RgbImage::from_fn(24, 20, |x, y| Rgb([x as u8, y as u8, 42]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn github_crop_preserves_original_retries_orphan_upload_and_restores_after_refresh() {
        let original = crop_fixture();
        let transport = CropTransport::new(original.clone());
        let provider = assets_provider(transport.clone());
        let first = provider.get("42").unwrap();
        let revision = first.attachments[0].revision.as_deref().unwrap().to_owned();
        let crop = hotsheet_model::ImageCrop {
            x: 3,
            y: 2,
            width: 12,
            height: 10,
        };
        let markup = || hotsheet_ticketing::store::AttachmentMarkup {
            annotations: vec![],
            crop: Some(crop),
        };
        transport.state.lock_or_recover().fail_patch_once = true;
        assert!(
            provider
                .set_attachment_markup("42", ATTACHMENT_ID, Some(&revision), markup())
                .is_err()
        );
        assert_eq!(transport.state.lock_or_recover().uploads, 1);
        let pending = provider.get("42").unwrap();
        assert_eq!(pending.attachments[0].crop, Some(crop));
        assert_eq!(
            image::load_from_memory(&provider.attachment_bytes("42", ATTACHMENT_ID).unwrap())
                .unwrap()
                .width(),
            12
        );
        let cropped = provider
            .set_attachment_markup("42", ATTACHMENT_ID, Some(&revision), markup())
            .unwrap();
        assert_eq!(transport.state.lock_or_recover().uploads, 1);
        assert_eq!(cropped.attachments[0].crop, Some(crop));
        let cropped_comment = transport.state.lock_or_recover().comment.clone();
        let (_, cropped_marker) = github_attachments::parse_comment(&cropped_comment).unwrap();
        assert_eq!(cropped_marker.sha.as_deref(), Some("blobsha1"));
        assert!(cropped_marker.rendition_sha.is_some());
        assert!(cropped_comment.contains(cropped_marker.rendition_path.as_deref().unwrap()));
        assert_eq!(
            provider
                .attachment_original_bytes("42", ATTACHMENT_ID)
                .unwrap(),
            original
        );
        let rendition = provider.attachment_bytes("42", ATTACHMENT_ID).unwrap();
        assert_eq!(image::load_from_memory(&rendition).unwrap().width(), 12);
        let annotation = hotsheet_model::MediaAnnotation {
            id: "review".into(),
            x: 1_000,
            y: 2_000,
            width: 3_000,
            height: 2_000,
            start_ms: None,
            end_ms: None,
            text: "Look here".into(),
            shape: None,
            intents: vec![],
        };
        let annotated = provider
            .set_attachment_markup(
                "42",
                ATTACHMENT_ID,
                cropped.attachments[0].revision.as_deref(),
                hotsheet_ticketing::store::AttachmentMarkup {
                    annotations: vec![annotation.clone()],
                    crop: Some(crop),
                },
            )
            .unwrap();
        assert_eq!(transport.state.lock_or_recover().uploads, 1);
        assert_eq!(
            annotated.attachments[0].annotations,
            vec![annotation.clone()]
        );
        assert_eq!(
            provider.attachment_bytes("42", ATTACHMENT_ID).unwrap(),
            rendition
        );
        let stale = provider.set_attachment_markup(
            "42",
            ATTACHMENT_ID,
            Some(&revision),
            hotsheet_ticketing::store::AttachmentMarkup {
                annotations: vec![],
                crop: Some(hotsheet_model::ImageCrop {
                    x: 1,
                    y: 1,
                    width: 10,
                    height: 10,
                }),
            },
        );
        assert!(matches!(stale, Err(ProviderError::Conflict { .. })));
        let current_revision = annotated.attachments[0].revision.as_deref();
        let restored = provider
            .set_attachment_markup(
                "42",
                ATTACHMENT_ID,
                current_revision,
                hotsheet_ticketing::store::AttachmentMarkup {
                    annotations: vec![annotation.clone()],
                    crop: None,
                },
            )
            .unwrap();
        assert!(restored.attachments[0].crop.is_none());
        assert_eq!(restored.attachments[0].annotations, vec![annotation]);
        assert_eq!(
            provider.attachment_bytes("42", ATTACHMENT_ID).unwrap(),
            original
        );
    }

    #[test]
    fn concurrent_crop_writers_choose_one_contents_revision_and_preserve_its_comment() {
        let transport = CropTransport::new(crop_fixture());
        let provider = assets_provider(transport.clone());
        for crops in [
            [
                hotsheet_model::ImageCrop {
                    x: 1,
                    y: 1,
                    width: 10,
                    height: 10,
                },
                hotsheet_model::ImageCrop {
                    x: 5,
                    y: 2,
                    width: 12,
                    height: 9,
                },
            ],
            [
                hotsheet_model::ImageCrop {
                    x: 0,
                    y: 0,
                    width: 8,
                    height: 8,
                },
                hotsheet_model::ImageCrop {
                    x: 3,
                    y: 4,
                    width: 14,
                    height: 10,
                },
            ],
        ] {
            let revision = provider.get("42").unwrap().attachments[0]
                .revision
                .clone()
                .unwrap();
            *transport.manifest_gate.lock_or_recover() = Some(Arc::new(std::sync::Barrier::new(2)));
            let writers = crops.map(|crop| {
                let provider = provider.clone();
                let revision = revision.clone();
                std::thread::spawn(move || {
                    provider.set_attachment_markup(
                        "42",
                        ATTACHMENT_ID,
                        Some(&revision),
                        hotsheet_ticketing::store::AttachmentMarkup {
                            annotations: vec![],
                            crop: Some(crop),
                        },
                    )
                })
            });
            let results = writers.map(|writer| writer.join().unwrap());
            *transport.manifest_gate.lock_or_recover() = None;
            assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
            assert!(
                results
                    .iter()
                    .any(|result| matches!(result, Err(ProviderError::Conflict { .. })))
            );
            let winner = results.into_iter().find_map(Result::ok).unwrap();
            let current = provider.get("42").unwrap();
            assert_eq!(current.attachments[0].crop, winner.attachments[0].crop);
            let state = transport.state.lock_or_recover();
            let path = "hotsheet-attachments/.hotsheet-markers/ATTACHMENT_ID.json"
                .replace("ATTACHMENT_ID", ATTACHMENT_ID);
            let sha = state.files.get(&path).unwrap();
            let manifest: AttachmentRevisionManifest =
                serde_json::from_slice(state.blobs.get(sha).unwrap()).unwrap();
            assert_eq!(manifest.body, state.comment);
        }
        let current = provider.get("42").unwrap();
        let mut state = transport.state.lock_or_recover();
        let (_, mut manual) = github_attachments::parse_comment(&state.comment).unwrap();
        manual.batch_label = Some("Edited on GitHub".into());
        state.comment =
            github_attachments::compose_comment(ATTACHMENT_ID, "https://x/manual", &manual);
        let manual_body = state.comment.clone();
        drop(state);
        let conflict = provider.set_attachment_markup(
            "42",
            ATTACHMENT_ID,
            current.attachments[0].revision.as_deref(),
            hotsheet_ticketing::store::AttachmentMarkup {
                annotations: vec![],
                crop: None,
            },
        );
        assert!(matches!(conflict, Err(ProviderError::Conflict { .. })));
        assert_eq!(transport.state.lock_or_recover().comment, manual_body);
    }

    #[test]
    fn attachments_are_unsupported_without_an_assets_repository() {
        let transport = FakeTransport::with(vec![]);
        let github = provider(transport.clone());
        let capabilities = github.descriptor().capabilities;
        assert!(!capabilities.attachments);
        assert!(!capabilities.attachment_edit);
        let error = github
            .add_attachment("42", evidence(ATTACHMENT_ID, "a.txt"), b"x".to_vec())
            .unwrap_err();
        assert!(matches!(
            error,
            ProviderError::Unsupported {
                capability: "attachments",
                ..
            }
        ));
        assert!(transport.requests.lock_or_recover().is_empty());
        let assets = assets_provider(FakeTransport::with(vec![]));
        assert!(assets.descriptor().capabilities.attachments);
        assert!(!assets.descriptor().capabilities.attachment_edit);
    }

    #[test]
    fn add_attachment_commits_to_the_assets_repository_and_links_it_from_a_comment() {
        let path = format!("hotsheet-attachments/{ATTACHMENT_ID}-shot_1.png");
        let transport = FakeTransport::with(vec![
            response(200, json!([])),
            response(201, json!({ "content": content_file(&path) })),
            response(201, json!({"id": 7})),
            response(200, issue(42, "broken widget", "details")),
            response(
                200,
                json!([
                    {"id": 5, "body": "a human note", "created_at": "2026-10-01T00:00:01Z"},
                    uploaded_comment(6, ATTACHMENT_ID, "shot_1.png"),
                ]),
            ),
            response(404, json!({"message":"Not Found"})),
        ]);
        let ticket = assets_provider(transport.clone())
            .add_attachment(
                "42",
                evidence(ATTACHMENT_ID, "shot 1.png"),
                vec![0, 159, 255],
            )
            .unwrap();
        let requests = transport.requests.lock_or_recover();
        let (method, url, _, body) = &requests[1];
        assert_eq!(method, "PUT");
        assert_eq!(
            url,
            &format!("https://api.test/repos/acme/assets/contents/{path}")
        );
        let body = body.as_ref().unwrap();
        assert_eq!(body["branch"], "main");
        assert_eq!(body["content"], "AJ//");
        assert_eq!(
            body["message"],
            "Upload attachment: shot 1.png (acme/widgets#42)"
        );
        let (method, url, _, comment) = &requests[2];
        assert_eq!(method, "POST");
        assert_eq!(
            url,
            "https://api.test/repos/acme/widgets/issues/42/comments"
        );
        let comment = comment.as_ref().unwrap()["body"]
            .as_str()
            .unwrap()
            .to_owned();
        // A non-github.com API base links the Enterprise file page's raw form.
        assert!(
            comment.starts_with(&format!(
                "![shot 1.png](https://ghe.test/acme/assets/raw/main/{path})"
            )),
            "{comment}"
        );
        let (id, marker) = github_attachments::parse_comment(&comment).unwrap();
        assert_eq!(id, ATTACHMENT_ID);
        assert_eq!(marker.sha.as_deref(), Some("blobsha1"));
        assert_eq!(marker.batch_label.as_deref(), Some("Repro"));
        // The link comment projects as an attachment and is not repeated as a note.
        assert_eq!(ticket.notes.len(), 1);
        assert_eq!(ticket.notes[0].text, "a human note");
        assert_eq!(ticket.attachments.len(), 1);
        let attachment = &ticket.attachments[0];
        assert_eq!(attachment.id, ATTACHMENT_ID);
        assert_eq!(attachment.filename, "shot_1.png");
        assert_eq!(attachment.created_at, "2026-10-01T00:00:05Z");
        assert_eq!(attachment.batch_id.as_deref(), Some("batch-1"));
        assert_eq!(
            attachment.purpose,
            Some(hotsheet_model::AttachmentPurpose::ProblemEvidence)
        );
    }

    #[test]
    fn attachment_permission_failure_names_the_required_app_and_installation_access() {
        let transport = FakeTransport::with(vec![
            response(200, json!([])),
            response(
                403,
                json!({"message": "Resource not accessible by integration"}),
            ),
        ]);
        let error = assets_provider(transport.clone())
            .add_attachment(
                "42",
                evidence(ATTACHMENT_ID, "proof.png"),
                b"proof".to_vec(),
            )
            .unwrap_err();
        let ProviderError::Authentication { message, .. } = error else {
            panic!("expected GitHub authentication error");
        };
        assert!(message.contains("acme/assets"), "{message}");
        assert!(message.contains("Contents (read and write)"), "{message}");
        assert!(
            message.contains("installation owner must approve"),
            "{message}"
        );
        assert_eq!(transport.requests.lock_or_recover().len(), 2);
    }

    #[test]
    fn github_com_links_use_the_permanent_raw_url() {
        let path = format!("hotsheet-attachments/{ATTACHMENT_ID}-notes.txt");
        let transport = FakeTransport::with(vec![
            response(200, json!([])),
            response(201, json!({ "content": content_file(&path) })),
            response(201, json!({"id": 7})),
            response(200, issue(42, "broken widget", "details")),
            response(200, json!([])),
        ]);
        let config = GitHubConfig::new("github-main", "acme/widgets", "t")
            .with_attachments(GitHubAttachmentRepository::new("acme/assets", None, None).unwrap());
        GitHubProvider::new(config, transport.clone())
            .add_attachment("42", evidence(ATTACHMENT_ID, "notes.txt"), b"hi".to_vec())
            .unwrap();
        let requests = transport.requests.lock_or_recover();
        assert!(
            requests[1]
                .1
                .starts_with("https://api.github.com/repos/acme/assets/contents/")
        );
        let comment = requests[2].3.as_ref().unwrap()["body"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(comment.starts_with(&format!(
            "[notes.txt](https://raw.githubusercontent.com/acme/assets/main/{path})"
        )));
    }

    #[test]
    fn a_retried_attachment_is_not_uploaded_or_linked_twice() {
        // Already linked: only the read happens.
        let linked = FakeTransport::with(vec![
            response(200, json!([uploaded_comment(6, ATTACHMENT_ID, "a.txt")])),
            response(200, issue(42, "broken widget", "details")),
            response(200, json!([uploaded_comment(6, ATTACHMENT_ID, "a.txt")])),
            response(404, json!({"message":"Not Found"})),
        ]);
        let ticket = assets_provider(linked.clone())
            .add_attachment("42", evidence(ATTACHMENT_ID, "a.txt"), b"x".to_vec())
            .unwrap();
        assert_eq!(ticket.attachments.len(), 1);
        assert!(
            linked
                .requests
                .lock_or_recover()
                .iter()
                .all(|(method, ..)| method == "GET")
        );
        // Uploaded but never linked (the comment failed): the existing file is reused.
        let path = format!("hotsheet-attachments/{ATTACHMENT_ID}-a.txt");
        let half = FakeTransport::with(vec![
            response(200, json!([])),
            response(422, json!({"message": "\"sha\" wasn't supplied."})),
            response(200, content_file(&path)),
            response(201, json!({"id": 8})),
            response(200, issue(42, "broken widget", "details")),
            response(200, json!([uploaded_comment(8, ATTACHMENT_ID, "a.txt")])),
            response(404, json!({"message":"Not Found"})),
        ]);
        let ticket = assets_provider(half.clone())
            .add_attachment("42", evidence(ATTACHMENT_ID, "a.txt"), b"x".to_vec())
            .unwrap();
        assert_eq!(ticket.attachments.len(), 1);
        let requests = half.requests.lock_or_recover();
        assert_eq!(
            requests[2].1,
            format!("https://api.test/repos/acme/assets/contents/{path}?ref=main")
        );
        assert_eq!(requests[3].0, "POST");
    }

    #[test]
    fn a_failed_upload_surfaces_the_github_error_and_posts_no_comment() {
        let transport = FakeTransport::with(vec![
            response(200, json!([])),
            response(422, json!({"message": "Branch media not found"})),
            response(404, json!({"message": "Not Found"})),
        ]);
        let error = assets_provider(transport.clone())
            .add_attachment("42", evidence(ATTACHMENT_ID, "a.txt"), b"x".to_vec())
            .unwrap_err();
        assert!(
            error.to_string().contains("Branch media not found"),
            "{error}"
        );
        assert_eq!(transport.requests.lock_or_recover().len(), 3);
        let invalid = assets_provider(FakeTransport::with(vec![]))
            .add_attachment("42", evidence("../x", "a.txt"), b"x".to_vec())
            .unwrap_err();
        assert!(matches!(invalid, ProviderError::InvalidNativeId { .. }));
    }

    #[test]
    fn attachment_bytes_read_the_blob_through_the_authenticated_api() {
        let transport = FakeTransport::with(vec![
            response(200, json!([uploaded_comment(6, ATTACHMENT_ID, "a.bin")])),
            response(404, json!({"message":"Not Found"})),
            response(
                200,
                json!({"content": "AJ//\nAA==\n", "encoding": "base64"}),
            ),
            response(200, json!([uploaded_comment(6, ATTACHMENT_ID, "a.bin")])),
        ]);
        let github = assets_provider(transport.clone());
        assert_eq!(
            github.attachment_bytes("42", ATTACHMENT_ID).unwrap(),
            vec![0, 159, 255, 0]
        );
        assert_eq!(
            transport.requests.lock_or_recover()[2].1,
            "https://api.test/repos/acme/assets/git/blobs/blobsha1"
        );
        assert!(matches!(
            github.attachment_bytes("42", "01K6OTHER").unwrap_err(),
            ProviderError::NotFound { .. }
        ));
    }

    #[test]
    fn from_connection_reads_and_validates_the_assets_repository_settings() {
        let mut connection = ProviderConnection {
            id: "gh".into(),
            provider: "github".into(),
            locator: "acme/widgets".into(),
            name: None,
            default: false,
            settings: json!({"attachment_repo": "acme/assets", "attachment_branch": "media"}),
            disabled: false,
        };
        let config = GitHubConfig::from_connection(&connection, "t").unwrap();
        let assets = config.attachments.unwrap();
        assert_eq!(assets.folder, "hotsheet-attachments");
        assert_eq!(assets.branch, "media");
        connection.settings = json!({"attachment_repo": "not-a-repo"});
        assert!(GitHubConfig::from_connection(&connection, "t").is_err());
        connection.settings = json!({});
        assert!(
            GitHubConfig::from_connection(&connection, "t")
                .unwrap()
                .attachments
                .is_none()
        );
    }
}

#[cfg(test)]
#[path = "github_live_tests.rs"]
mod live_tests;
