use hotsheet_sync::secret::SecretString;
use std::sync::Arc;
use std::time::Instant;

use hotsheet_model::{CloseReason, NoteKind, Priority, ReviewRequest, Status, Timestamp};
use hotsheet_ticketing::advisory_claim::{
    AdvisoryClaimEvent, AdvisoryClaimEventKind, AdvisoryClaimProjection, reconcile_claims,
    valid_write_event,
};
use hotsheet_ticketing::advisory_claim_v2::{self, MAX_CLOCK_SKEW_MS};
use hotsheet_ticketing::ops::NoteMetadataInput;
use hotsheet_ticketing::{
    ApiNote, ApiTicket, MutationContext, ProviderCapabilities, ProviderConnection,
    ProviderDescriptor, ProviderDraft, ProviderError, ProviderKeysetPage, ProviderMutationTiming,
    ProviderPatch, ProviderTicketPage, ProviderTicketSummary, SortKey, TicketCollection,
    TicketProvider, TicketQuery, TicketRef, checkout_order::MergeKey, compare_provider_tickets,
    filter_provider_ticket_page, keyset_page_from_native_pages, keyset_page_from_rows,
    provider_text_matches, unbounded_query,
};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::common::{
    self, MAX_HISTORY_PAGES, NATIVE_KEYSET_PAGE, basic_credentials, parse_json,
    strip_transfer_markers, transfer_marker, transfer_suffix,
};
use crate::http_failure::{self, ProviderHttpPolicy};
use crate::note_trailer;

mod attachments;

/// Label-only Trash, restore, and permission-checked permanent deletion (HS2-73Z1R8).
#[path = "jira_trash.rs"]
mod trash;

/// Up Next through a per-source label (HS2-W95F5Z).
#[path = "jira_up_next.rs"]
pub mod up_next;

const CLAIM_PROPERTY_PREFIX: &str = "hotsheet.advisory.v1.";
const CLAIM_V2_PROPERTY_PREFIX: &str = "hotsheet.advisory.v2.";
const MAX_CLAIM_PROPERTIES: usize = 1000;

struct ClaimPropertySnapshot {
    events: Vec<AdvisoryClaimEvent>,
    keys: Vec<String>,
    total_keys: usize,
    date_ms: Option<i64>,
}

use crate::github::{GitHubTransport as HttpTransport, HttpResponse, UreqGitHubTransport};

#[derive(Debug, Clone)]
pub struct JiraConfig {
    pub connection_id: String,
    pub project_key: String,
    /// The Jira site URL; browse links always use it.
    pub base_url: String,
    /// The account email a pasted API token belongs to; empty for an OAuth sign-in.
    pub email: String,
    /// The Atlassian API gateway root (`{api_base}/ex/jira/{cloud_id}`) of a source signed
    /// in with OAuth 2.0 (3LO), whose `token` is then a bearer access token (HS2-HP35HT).
    /// `None` for a pasted API token, sent as Basic auth to `base_url`.
    pub api_root: Option<String>,
    pub token: SecretString,
    pub default: bool,
    /// The label that marks an issue as Up Next (HS2-W95F5Z); see [`up_next`].
    pub up_next_label: String,
    /// Groups through `hs-group:<id>` labels (HS2-PQ4A2C); off by default.
    pub group_labels: bool,
}

/// The settings key holding a signed-in source's Atlassian cloud id (HS2-HP35HT).
pub const CLOUD_ID_SETTING: &str = "cloud_id";
/// The settings key holding a signed-in source's API gateway (default `https://api.atlassian.com`).
pub const API_BASE_SETTING: &str = "api_base";

/// The API gateway root of a source signed in with Atlassian OAuth (HS2-HP35HT), or `None`
/// for a pasted API token. The gateway must be https (or loopback http for fake servers).
pub fn oauth_api_root(connection: &ProviderConnection) -> Result<Option<String>, ProviderError> {
    let Some(cloud_id) = connection
        .settings
        .get(CLOUD_ID_SETTING)
        .and_then(Value::as_str)
    else {
        return Ok(None);
    };
    let invalid = |message: &str| ProviderError::Conflict {
        ticket: connection.id.clone(),
        message: message.into(),
    };
    if cloud_id.is_empty()
        || !cloud_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(invalid("settings.cloud_id is not an Atlassian cloud id"));
    }
    let api_base = connection
        .settings
        .get(API_BASE_SETTING)
        .and_then(Value::as_str)
        .unwrap_or(crate::jira_oauth::API_BASE)
        .trim_end_matches('/');
    crate::jira_oauth::secure_base(api_base, "API base")
        .map_err(|error| invalid(&error.to_string()))?;
    Ok(Some(format!("{api_base}/ex/jira/{cloud_id}")))
}

impl JiraConfig {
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
            provider: "jira".into(),
            display_name: format!("Jira {}", self.project_key),
            locator: self.project_key.clone(),
            default: self.default,
            capabilities: capabilities(self.group_labels),
        }
    }

    pub fn from_connection(
        connection: &ProviderConnection,
        token: impl Into<String>,
    ) -> Result<Self, ProviderError> {
        let base_url = connection.settings.get("base_url").and_then(Value::as_str);
        let email = connection.settings.get("email").and_then(Value::as_str);
        if !connection.is_provider(ProviderKind::Jira)
            || connection.locator.is_empty()
            || base_url.is_none()
        {
            return Err(ProviderError::Conflict {
                ticket: connection.id.clone(),
                message:
                    "Jira requires locator=<project key>, settings.base_url, and settings.email"
                        .into(),
            });
        }
        // HS2-HP35HT: an OAuth sign-in (settings.cloud_id) needs no account email.
        let api_root = oauth_api_root(connection)?;
        if api_root.is_none() && email.is_none() {
            return Err(ProviderError::Conflict {
                ticket: connection.id.clone(),
                message:
                    "Jira requires locator=<project key>, settings.base_url, and settings.email"
                        .into(),
            });
        }
        let up_next_label = up_next::configured_label(connection)?;
        Ok(Self {
            connection_id: connection.id.clone(),
            project_key: connection.locator.clone(),
            base_url: base_url.unwrap().trim_end_matches('/').into(),
            email: email.unwrap_or_default().into(),
            api_root,
            token: SecretString::new(token),
            default: connection.default,
            up_next_label,
            group_labels: crate::group_label::enabled(&connection.id, &connection.settings)?,
        })
    }
}

#[derive(Clone)]
pub struct JiraProvider {
    config: JiraConfig,
    transport: Arc<dyn HttpTransport>,
}

impl JiraProvider {
    pub fn new(config: JiraConfig, transport: Arc<dyn HttpTransport>) -> Self {
        Self { config, transport }
    }

    pub fn live(config: JiraConfig) -> Self {
        Self::new(config, Arc::new(UreqGitHubTransport))
    }

    fn endpoint(&self, suffix: &str) -> String {
        format!(
            "{}/rest/api/3/{}",
            self.config
                .api_root
                .as_deref()
                .unwrap_or(&self.config.base_url),
            suffix.trim_start_matches('/')
        )
    }

    /// The `Authorization` header value: a bearer access token for an OAuth sign-in
    /// (HS2-HP35HT), otherwise Basic auth with the account email and pasted API token.
    fn authorization(&self) -> String {
        if self.config.api_root.is_some() {
            return format!("Bearer {}", self.config.token.expose());
        }
        let credentials = basic_credentials(&self.config.email, self.config.token.expose());
        format!("Basic {credentials}")
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        body: Option<&Value>,
    ) -> Result<HttpResponse, ProviderError> {
        let response = self.send(method, url, body)?;
        self.checked(url, response)
    }

    /// One authenticated request whose status the caller interprets itself.
    fn send(
        &self,
        method: &str,
        url: &str,
        body: Option<&Value>,
    ) -> Result<HttpResponse, ProviderError> {
        let headers = [
            ("Authorization", self.authorization()),
            ("Accept", "application/json".into()),
            ("User-Agent", "hotsheet2".into()),
        ];
        self.transport
            .request(method, url, &headers, body)
            .map_err(|message| http_failure::unavailable(&self.config.connection_id, message))
    }

    /// Map a Jira status to a typed provider error (shared by JSON and binary requests).
    fn checked(&self, url: &str, response: HttpResponse) -> Result<HttpResponse, ProviderError> {
        http_failure::classify_status(
            ProviderHttpPolicy::Jira,
            &self.config.connection_id,
            url,
            response,
        )
    }

    fn json<T: for<'de> Deserialize<'de>>(
        &self,
        response: HttpResponse,
    ) -> Result<T, ProviderError> {
        parse_json(
            ProviderHttpPolicy::Jira,
            &self.config.connection_id,
            &response.body,
        )
    }

    fn issue(&self, key: &str) -> Result<JiraIssue, ProviderError> {
        validate_key(key)?;
        let response = self.request("GET", &self.endpoint(&format!("issue/{key}")), None)?;
        self.json(response)
    }

    fn claim_ticket_ref(&self, native_id: &str) -> TicketRef {
        TicketRef {
            connection_id: self.config.connection_id.clone(),
            native_id: native_id.to_owned(),
        }
    }

    fn claim_properties(&self, native_id: &str) -> Result<ClaimPropertySnapshot, ProviderError> {
        validate_key(native_id)?;
        let response = self.request(
            "GET",
            &self.endpoint(&format!("issue/{native_id}/properties")),
            None,
        )?;
        let provider_date = response.headers.get("date").and_then(|date| {
            time::OffsetDateTime::parse(date, &time::format_description::well_known::Rfc2822)
                .ok()
                .map(|value| value.unix_timestamp().saturating_mul(1000))
        });
        let listing: JiraPropertyKeys = self.json(response)?;
        let total_keys = listing.keys.len();
        if total_keys > MAX_CLAIM_PROPERTIES {
            return self.unsupported("bounded advisory claim property scan");
        }
        let mut keys = listing
            .keys
            .into_iter()
            .map(|entry| entry.key)
            .filter(|key| {
                key.starts_with(CLAIM_PROPERTY_PREFIX) || key.starts_with(CLAIM_V2_PROPERTY_PREFIX)
            })
            .collect::<Vec<_>>();
        keys.sort();
        let mut events = Vec::with_capacity(keys.len());
        for (index, key) in keys.iter().enumerate() {
            let response = self.request(
                "GET",
                &self.endpoint(&format!("issue/{native_id}/properties/{key}")),
                None,
            )?;
            let property: JiraPropertyValue = self.json(response)?;
            let mut event: AdvisoryClaimEvent =
                serde_json::from_value(property.value).map_err(|error| {
                    ProviderError::Conflict {
                        ticket: self.claim_ticket_ref(native_id).qualified(),
                        message: format!("invalid advisory claim property {key}: {error}"),
                    }
                })?;
            if claim_property_key(&event) != *key {
                return Err(ProviderError::Conflict {
                    ticket: self.claim_ticket_ref(native_id).qualified(),
                    message: format!("advisory claim property key mismatch: {key}"),
                });
            }
            event.provider_order = (index + 1) as u64;
            events.push(event);
        }
        Ok(ClaimPropertySnapshot {
            events,
            keys,
            total_keys,
            date_ms: provider_date,
        })
    }

    /// HS2-HTYZAG: only a completely validated, time-fenced v2 snapshot can
    /// authorize exact-key deletion. A partial failure leaves inert v2 events
    /// that the next attempt can safely rediscover; v1 is never a candidate.
    fn prune_settled_claim_properties(
        &self,
        native_id: &str,
        snapshot: ClaimPropertySnapshot,
        now_unix_ms: i64,
        skew_allowance_ms: i64,
    ) -> Result<ClaimPropertySnapshot, ProviderError> {
        let ticket = self.claim_ticket_ref(native_id);
        let clock = self.claim_provider_now(
            native_id,
            now_unix_ms,
            snapshot.date_ms,
            snapshot
                .events
                .iter()
                .any(|event| event.operation_id.starts_with("v2:")),
        )?;
        let projection = reconcile_claims(
            &ticket,
            &snapshot.events,
            clock,
            skew_allowance_ms.min(MAX_CLOCK_SKEW_MS),
        );
        if projection.conflicted {
            return Ok(snapshot);
        }
        let keys = snapshot
            .keys
            .iter()
            .zip(&snapshot.events)
            .filter(|(_, event)| advisory_claim_v2::reclaimable(event, &ticket, clock))
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        if keys.is_empty() {
            return Ok(snapshot);
        }
        for key in keys {
            let response = self.request(
                "DELETE",
                &self.endpoint(&format!("issue/{native_id}/properties/{key}")),
                None,
            )?;
            if response.status != 204 {
                return Err(ProviderError::Conflict {
                    ticket: ticket.qualified(),
                    message: format!(
                        "unexpected Jira advisory property DELETE status: {}",
                        response.status
                    ),
                });
            }
        }
        let after = self.claim_properties(native_id)?;
        let after_clock = self.claim_provider_now(
            native_id,
            now_unix_ms,
            after.date_ms,
            after
                .events
                .iter()
                .any(|event| event.operation_id.starts_with("v2:")),
        )?;
        if reconcile_claims(
            &ticket,
            &after.events,
            after_clock,
            skew_allowance_ms.min(MAX_CLOCK_SKEW_MS),
        )
        .conflicted
        {
            return Err(ProviderError::Conflict {
                ticket: ticket.qualified(),
                message: "advisory claim conflict after Jira property cleanup".into(),
            });
        }
        Ok(after)
    }

    fn claim_provider_now(
        &self,
        native_id: &str,
        local_now_ms: i64,
        date_ms: Option<i64>,
        v2_required: bool,
    ) -> Result<i64, ProviderError> {
        if !v2_required {
            return Ok(local_now_ms);
        }
        let Some(provider_now_ms) = date_ms else {
            return Err(ProviderError::Conflict {
                ticket: self.claim_ticket_ref(native_id).qualified(),
                message: "Jira advisory v2 requires a valid provider Date header".into(),
            });
        };
        if local_now_ms.abs_diff(provider_now_ms) > MAX_CLOCK_SKEW_MS as u64 {
            return Err(ProviderError::Conflict {
                ticket: self.claim_ticket_ref(native_id).qualified(),
                message: "Jira advisory clock is outside the 60-second skew bound".into(),
            });
        }
        // The earlier clock delays expiry for mixed v1/v2 reads. A Date ahead
        // of the machine clock must not shorten a legacy live claim.
        Ok(local_now_ms.min(provider_now_ms))
    }

    /// When the issue left the `done` status category, from its changelog (HS2-N3RMTV).
    /// Changelog items carry status ids but not categories, so the status catalogue is read
    /// only when the changelog has a status transition at all.
    fn reopen_times(&self, key: &str) -> Result<Vec<String>, ProviderError> {
        let mut transitions = Vec::new();
        let mut start_at = 0usize;
        for _ in 0..MAX_HISTORY_PAGES {
            let response = self.request(
                "GET",
                &self.endpoint(&format!(
                    "issue/{key}/changelog?startAt={start_at}&maxResults=100"
                )),
                None,
            )?;
            let page: JiraChangelog = self.json(response)?;
            let len = page.values.len();
            for history in page.values {
                for item in history.items {
                    if item.field == "status"
                        && let (Some(from), Some(to)) = (item.from, item.to)
                    {
                        transitions.push((history.created.clone(), from, to));
                    }
                }
            }
            start_at += len;
            if page.is_last || len == 0 {
                break;
            }
        }
        if transitions.is_empty() {
            return Ok(Vec::new());
        }
        let response = self.request("GET", &self.endpoint("status"), None)?;
        let done = self
            .json::<Vec<JiraStatusEntry>>(response)?
            .into_iter()
            .filter(|status| status.status_category.key == "done")
            .map(|status| status.id)
            .collect::<std::collections::HashSet<_>>();
        Ok(transitions
            .into_iter()
            .filter(|(_, from, to)| done.contains(from) && !done.contains(to))
            .map(|(created, _, _)| created)
            .collect())
    }

    /// Every issue comment (HS2-9GS5TS), paging by `startAt` until `total` is reached, so
    /// comments past the first 100 — the newest scored note or an `add_note` idempotency
    /// marker — are never dropped. Without `total`, a short page ends the list.
    fn comments(&self, key: &str) -> Result<Vec<JiraComment>, ProviderError> {
        const PAGE: usize = 100;
        let mut comments = Vec::new();
        for _ in 0..MAX_HISTORY_PAGES {
            let start_at = comments.len();
            let response = self.request(
                "GET",
                &self.endpoint(&format!(
                    "issue/{key}/comment?startAt={start_at}&maxResults={PAGE}"
                )),
                None,
            )?;
            let page: JiraComments = self.json(response)?;
            let len = page.comments.len();
            comments.extend(page.comments);
            let done = match page.total {
                Some(total) => comments.len() >= total,
                None => len < PAGE,
            };
            if done || len == 0 {
                break;
            }
        }
        Ok(comments)
    }

    /// Reject filters the native page API cannot evaluate (shared by paged reads).
    fn check_query_filters(&self, query: &TicketQuery) -> Result<(), ProviderError> {
        if query.review_requested.is_some()
            || query.review_by.is_some()
            || query.claimed.is_some()
            || query.blocked.is_some()
            || query.page_after.is_some()
            || query.close_reason.is_some()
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
            return self.unsupported("requested query filter");
        }
        Ok(())
    }

    fn issue_page(
        &self,
        cursor: Option<&str>,
        filter: &str,
        limit: usize,
        sort: SortKey,
    ) -> Result<(Vec<JiraIssue>, Option<String>), ProviderError> {
        let order = match sort {
            SortKey::Id => "key",
            SortKey::Created => "created",
            _ => "updated",
        };
        let jql = format!(
            "project = {}{filter} ORDER BY {order} ASC",
            self.config.project_key
        );
        let response=self.request("POST",&self.endpoint("search/jql"),Some(&json!({"jql":jql,"nextPageToken":cursor,"maxResults":limit.min(100),"fields":["summary","description","status","priority","issuetype","labels","assignee","created","updated","resolutiondate"]})))?;
        let page: JiraSearch = self.json(response)?;
        let next = if page.is_last {
            None
        } else {
            page.next_page_token
        };
        Ok((page.issues, next))
    }

    fn list_issues(&self, filter: &str) -> Result<Vec<JiraIssue>, ProviderError> {
        let mut next_page_token: Option<String> = None;
        let mut issues = Vec::new();
        loop {
            let (page, next) =
                self.issue_page(next_page_token.as_deref(), filter, 100, SortKey::Updated)?;
            issues.extend(page);
            let Some(next) = next else { break };
            next_page_token = Some(next);
        }
        Ok(issues)
    }

    /// A label write with this connection's group labels (HS2-PQ4A2C): unchanged when the
    /// mapping is off, so a hand-added `hs-group:` label stays an ordinary tag. Jira keeps a
    /// label list in the order written, so the provider's own order is kept.
    fn with_group_labels(
        &self,
        labels: Vec<String>,
        current: &[String],
        change: Option<&Option<String>>,
    ) -> Vec<String> {
        if !self.config.group_labels {
            return labels;
        }
        crate::group_label::apply(labels, current, change)
    }

    fn ticket(&self, issue: JiraIssue, comments: Vec<JiraComment>) -> ApiTicket {
        let details_with_marker = adf_to_text(issue.fields.description.as_ref());
        let workflow_status = match issue.fields.status.status_category.key.as_str() {
            "done" => Status::Completed,
            "indeterminate" => Status::Started,
            _ => Status::NotStarted,
        };
        // The Trash label wins over the workflow status, which Delete leaves unchanged
        // (HS2-73Z1R8).
        let status = if trash::is_trashed(&issue.fields.labels) {
            Status::Deleted
        } else {
            workflow_status
        };
        let priority = issue
            .fields
            .priority
            .as_ref()
            .and_then(|value| parse_priority(&value.name))
            .unwrap_or_default();
        let url = format!("{}/browse/{}", self.config.base_url, issue.key);
        let notes = comments
            .into_iter()
            .map(|comment| {
                let (text, confidence) =
                    note_trailer::parse_comment(&adf_to_text(Some(&comment.body)));
                let (feedback_request, response_to) =
                    note_trailer::parse_feedback_metadata(&adf_to_text(Some(&comment.body)));
                ApiNote {
                    id: comment.id,
                    hotsheet_note_id: note_trailer::parse_note_id(&adf_to_text(Some(
                        &comment.body,
                    ))),
                    kind: note_trailer::parse_explicit_kind(&adf_to_text(Some(&comment.body)))
                        .unwrap_or_else(|| {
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
                    kind_explicit: note_trailer::parse_explicit_kind(&adf_to_text(Some(
                        &comment.body,
                    )))
                    .is_some(),
                    created_at: comment.created.clone(),
                    edited_at: comment.updated.unwrap_or(comment.created),
                    summary: None,
                    confidence,
                    feedback_for: None,
                    feedback_request,
                    response_to,
                    ai_feedback: hotsheet_model::AiFeedback::from_legacy_text(&text),
                    human_edited: false,
                    // HS2-Z3SBRQ: the AI author a Hot Sheet comment records.
                    actor: note_trailer::parse_note_actor(&adf_to_text(Some(&comment.body))),
                    text,
                }
            })
            .collect::<Vec<_>>();
        let latest_confidence = note_trailer::latest_confidence(status, &notes, None);
        let details = strip_transfer_markers(&details_with_marker);
        // Same projection as Markdown tickets, details marker included (HS2-NVD36W).
        let feedback_needed = hotsheet_ticketing::wire::api_feedback_needed(&notes, &details);
        let group_labels = self.config.group_labels;
        ApiTicket {
            group: group_labels
                .then(|| crate::group_label::group_of(&issue.fields.labels))
                .flatten(),
            connection_id: self.config.connection_id.clone(),
            native_id: issue.key.clone(),
            qualified_id: format!("{}:{}", self.config.connection_id, issue.key),
            native_url: Some(url),
            concurrency_token: Some(issue.fields.updated.clone()),
            pending_operation_ids: Vec::new(),
            id: issue.key.clone(),
            slug: issue.key,
            title: issue.fields.summary,
            details,
            category: issue.fields.issue_type.name,
            priority,
            status,
            started_phase: None,
            // HS2-W95F5Z: the source's label queues an open issue.
            up_next: status.is_active()
                && up_next::has_label(&issue.fields.labels, &self.config.up_next_label),
            feedback_needed,
            needs_review: false,
            tags: up_next::tags(issue.fields.labels, &self.config.up_next_label)
                .into_iter()
                .filter(|label| !(group_labels && crate::group_label::is_group_label(label)))
                .collect(),
            blocked_by: vec![],
            follow_ups: vec![],
            orchestration_links: Vec::new(),
            follow_up_link_error: None,
            blocked_reason: None,
            created_at: issue.fields.created,
            updated_at: issue.fields.updated,
            completed_at: issue.fields.resolution_date.clone(),
            verified_at: None,
            closed_at: issue.fields.resolution_date,
            // A Trash ticket keeps the close it had: a done issue stays closed in Trash.
            close_reason: (workflow_status == Status::Completed).then_some(CloseReason::Completed),
            duplicate_of: None,
            copied_from: None,
            transfer_operation_id: transfer_marker(&details_with_marker, "operation"),
            transferred_from: transfer_marker(&details_with_marker, "source"),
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
            assignees: issue
                .fields
                .assignee
                .into_iter()
                .map(|user| user.account_id)
                .collect(),
            review_requests: vec![],
            schema: 1,
            notes,
            latest_confidence,
            attachments: vec![],
            warnings: vec![],
            auto_context: vec![],
            created_by: None,
            due_on: None,
            milestone: None,
        }
    }

    fn unsupported<T>(&self, capability: &'static str) -> Result<T, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.config.connection_id.clone(),
            capability,
        })
    }
}

impl TicketProvider for JiraProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        self.config.descriptor()
    }

    fn group_directory(&self) -> Result<hotsheet_ticketing::groups::GroupDirectory, ProviderError> {
        if !self.config.group_labels {
            return self.unsupported("groups");
        }
        // Every issue of the project, Trash included: JQL cannot match a label prefix.
        Ok(crate::group_label::directory(
            self.list_issues("")?
                .into_iter()
                .map(|issue| self.ticket(issue, vec![])),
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
            let ticket = self.ticket(self.issue(native_id)?, vec![]);
            Ok((ticket.group, ticket.concurrency_token, ticket.status))
        })
    }

    fn query(&self, query: &TicketQuery) -> Result<Vec<ApiTicket>, ProviderError> {
        if query.review_requested.is_some()
            || query.review_by.is_some()
            || query.claimed.is_some()
            || query.blocked.is_some()
            || query.page_after.is_some()
            || query.close_reason.is_some()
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
            return self.unsupported("requested query filter");
        }
        let mut tickets = self
            .list_issues(&native_filter(query, &self.config.up_next_label))?
            .into_iter()
            .map(|issue| self.ticket(issue, vec![]))
            .filter(|ticket| provider_text_matches(ticket, query.text.as_deref()))
            .filter(|ticket| hotsheet_ticketing::provider_group_matches(ticket, query))
            .filter(|ticket| query.status.is_none_or(|value| ticket.status == value))
            .filter(|ticket| !query.up_next_only || ticket.up_next)
            .filter(|ticket| query.priority.is_none_or(|value| ticket.priority == value))
            .filter(|ticket| {
                query
                    .category
                    .as_deref()
                    .is_none_or(|value| ticket.category == value)
            })
            .filter(|ticket| query.tags.iter().all(|tag| ticket.tags.contains(tag)))
            // A trashed issue can keep an open workflow status, so openness and collections
            // follow the Hot Sheet status (HS2-73Z1R8).
            .filter(|ticket| {
                !query.open_only || matches!(ticket.status, Status::NotStarted | Status::Started)
            })
            .filter(|ticket| {
                query.collection.is_none_or(|collection| match collection {
                    TicketCollection::Trash => ticket.status == Status::Deleted,
                    TicketCollection::Archive => false,
                    TicketCollection::Queue | TicketCollection::All => {
                        ticket.status != Status::Deleted
                    }
                })
            })
            .filter(|ticket| {
                query
                    .closed
                    .is_none_or(|value| ticket.close_reason.is_some() == value)
            })
            .filter(|ticket| {
                query
                    .assignee
                    .as_deref()
                    .is_none_or(|value| ticket.assignees.iter().any(|a| a == value))
            })
            .filter(|ticket| {
                query.created_after.as_deref().is_none_or(|value| {
                    hotsheet_ticketing::timestamp_in_range(
                        &crate::native_time::rfc3339_offset(&ticket.created_at),
                        Some(value),
                        None,
                    )
                })
            })
            .filter(|ticket| {
                query.created_before.as_deref().is_none_or(|value| {
                    hotsheet_ticketing::timestamp_in_range(
                        &crate::native_time::rfc3339_offset(&ticket.created_at),
                        None,
                        Some(value),
                    )
                })
            })
            .filter(|ticket| {
                query.updated_after.as_deref().is_none_or(|value| {
                    hotsheet_ticketing::timestamp_in_range(
                        &crate::native_time::rfc3339_offset(&ticket.updated_at),
                        Some(value),
                        None,
                    )
                })
            })
            .filter(|ticket| {
                query.updated_before.as_deref().is_none_or(|value| {
                    hotsheet_ticketing::timestamp_in_range(
                        &crate::native_time::rfc3339_offset(&ticket.updated_at),
                        None,
                        Some(value),
                    )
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
        if query.descending
            || !matches!(
                query.sort,
                SortKey::Id | SortKey::Created | SortKey::Updated
            )
        {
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
        let (issues, next_cursor) = self.issue_page(
            cursor,
            &native_filter(query, &self.config.up_next_label),
            limit,
            query.sort,
        )?;
        Ok(ProviderTicketPage {
            items: filter_provider_ticket_page(
                issues
                    .into_iter()
                    .map(|issue| self.ticket(issue, vec![]))
                    .collect(),
                query,
            ),
            next_cursor,
        })
    }

    /// Value keyset (HS2-74H84S). Ascending creation/update order is natively keyset-safe;
    /// Jira orders issue keys numerically while the checkout `id` order compares native ids
    /// as strings, so every other sort resumes over the full filtered result.
    fn query_after(
        &self,
        query: &TicketQuery,
        after: Option<&MergeKey>,
        resume: Option<&str>,
        limit: usize,
    ) -> Result<ProviderKeysetPage, ProviderError> {
        if query.descending || !matches!(query.sort, SortKey::Created | SortKey::Updated) {
            return Ok(keyset_page_from_rows(
                self.query(&unbounded_query(query))?,
                query,
                after,
                limit,
            ));
        }
        self.check_query_filters(query)?;
        keyset_page_from_native_pages(query, after, resume, limit, |cursor| {
            let (issues, next) = self.issue_page(
                cursor,
                &native_filter(query, &self.config.up_next_label),
                NATIVE_KEYSET_PAGE,
                query.sort,
            )?;
            Ok((
                issues
                    .into_iter()
                    .map(|issue| self.ticket(issue, vec![]))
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
        let mut cursor = None;
        loop {
            let (issues, next) = self.issue_page(cursor.as_deref(), "", 100, SortKey::Updated)?;
            for issue in issues {
                summary.add_ticket(&self.ticket(issue, vec![]), now, day_starts)
            }
            let Some(next) = next else { break };
            cursor = Some(next)
        }
        Ok(summary)
    }

    fn find_transfer(&self, operation_id: &str) -> Result<Option<ApiTicket>, ProviderError> {
        Ok(self
            .list_issues("")?
            .into_iter()
            .find(|issue| {
                transfer_marker(&adf_to_text(issue.fields.description.as_ref()), "operation")
                    .as_deref()
                    == Some(operation_id)
            })
            .map(|issue| self.ticket(issue, vec![])))
    }

    fn get(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        let issue = self.issue(native_id)?;
        let files = issue.fields.attachment.clone();
        let mut ticket = self.ticket(issue, self.comments(native_id)?);
        // Native attachments with their Hot Sheet metadata properties (HS2-KE18XX).
        ticket.attachments = self.project_attachments(native_id, &files)?;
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

    fn create(&self, _: MutationContext, draft: ProviderDraft) -> Result<ApiTicket, ProviderError> {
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
            return self.unsupported("dependencies");
        }
        // HS2-3B895S: a new issue starts in the workflow's initial status, and the adapter
        // maps no transitions (see update), so any other initial status is refused before
        // a request rather than silently created as Not Started.
        if draft.status != Status::NotStarted {
            return self.unsupported("initial workflow status");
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
        let mut details = draft.details;
        if let Some(transfer) = draft.transfer {
            details.push_str(&format!(
                "\n\n<!-- hotsheet-transfer {} -->",
                json!({"operation":transfer.operation_id,"source":transfer.source.qualified()})
            ));
        }
        let response = self.request(
            "POST",
            &self.endpoint("issue"),
            Some(&json!({"fields":{
                "project":{"key":self.config.project_key},"summary":draft.title,
                "description":text_to_adf(&details),"issuetype":{"name":draft.category},
                "priority":{"name":priority_name(draft.priority)},
                // HS2-W95F5Z: a new issue is open, so Up Next is the source's label.
                "labels":self.with_group_labels(
                    up_next::write_labels(draft.tags, &[], false, Some(draft.up_next), false, &self.config.up_next_label),
                    &[],
                    group.as_ref(),
                )
            }})),
        )?;
        let created: JiraCreated = self.json(response)?;
        self.get(&created.key)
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
        _: Timestamp,
        patch: ProviderPatch,
    ) -> Result<(ApiTicket, ProviderMutationTiming), ProviderError> {
        let mut timing = ProviderMutationTiming::default();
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
        let read_started = Instant::now();
        let current = self.issue(native_id)?;
        timing.remote_read = read_started.elapsed();
        let token_started = Instant::now();
        if patch
            .expected_token
            .as_deref()
            .is_some_and(|value| value != current.fields.updated)
        {
            return Err(ProviderError::Conflict {
                ticket: format!("{}:{native_id}", self.config.connection_id),
                message: hotsheet_ticketing::provider::ISSUE_CHANGED_SINCE_READ.into(),
            });
        }
        timing.token_check = token_started.elapsed();
        // Delete is the one status change the adapter makes: it adds the Trash label and
        // leaves the workflow status alone (HS2-73Z1R8). Other statuses need workflow
        // transitions the adapter does not map.
        let trashed = match patch.status {
            None => trash::is_trashed(&current.fields.labels),
            Some(Status::Deleted) => true,
            Some(_) => return self.unsupported("status transitions"),
        };
        if patch
            .blocked_by
            .as_ref()
            .is_some_and(|value| !value.is_empty())
        {
            return self.unsupported("dependencies");
        }
        // HS2-DQTN62: the description is rich ADF (media, mentions, links, tables) that the
        // text round trip below cannot keep, so it is written only when the edit changes its
        // text. Trash, Restore, moves and title, type, priority or tag edits leave it alone.
        let current_details = adf_to_text(current.fields.description.as_ref());
        let description = patch.details.and_then(|mut details| {
            if let Some(suffix) = transfer_suffix(&current_details)
                && !details.contains("<!-- hotsheet-transfer ")
            {
                details.push_str(&suffix);
            }
            (details != current_details).then(|| text_to_adf(&details))
        });
        let mut fields = json!({
            "summary":patch.title.unwrap_or(current.fields.summary),
            "issuetype":{"name":patch.category.unwrap_or(current.fields.issue_type.name)},
            "priority":{"name":priority_name(patch.priority.unwrap_or_else(||current.fields.priority.as_ref().and_then(|value|parse_priority(&value.name)).unwrap_or_default()))},
            // Trash keeps the group label too, so Restore returns the ticket to its group.
            "labels":self.with_group_labels(
                up_next::write_labels(
                    patch.tags.unwrap_or_else(|| current.fields.labels.clone()),
                    &current.fields.labels,
                    trashed,
                    patch.up_next,
                    current.fields.status.status_category.key == "done",
                    &self.config.up_next_label,
                ),
                &current.fields.labels,
                group.as_ref(),
            )
        });
        if let Some(description) = description {
            fields["description"] = description;
        }
        let write_started = Instant::now();
        self.request(
            "PUT",
            &self.endpoint(&format!("issue/{native_id}")),
            Some(&json!({"fields":fields})),
        )?;
        timing.remote_write = write_started.elapsed();
        let ack_started = Instant::now();
        let ticket = self.get(native_id)?;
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

    /// The confidence rides on a `Confidence: NN%` comment paragraph (HS2-5YNASC).
    fn add_note_with_metadata(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        metadata: NoteMetadataInput,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        let note_marker = note_trailer::note_marker(ctx.generated_id);
        if self
            .comments(native_id)?
            .iter()
            .any(|comment| adf_to_text(Some(&comment.body)).contains(&note_marker))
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
            &self.endpoint(&format!("issue/{native_id}/comment")),
            Some(&json!({ "body": text_to_adf(&body) })),
        )?;
        self.get(native_id)
    }

    fn add_attachment(
        &self,
        native_id: &str,
        attachment: hotsheet_ticketing::wire::ApiAttachment,
        bytes: Vec<u8>,
    ) -> Result<ApiTicket, ProviderError> {
        self.add_native_attachment(native_id, attachment, bytes)
    }

    fn attachment_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        self.native_attachment_bytes(native_id, attachment_id, true)
    }

    fn attachment_original_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        self.native_attachment_bytes(native_id, attachment_id, false)
    }

    fn set_attachment_markup(
        &self,
        native_id: &str,
        attachment_id: &str,
        expected_revision: Option<&str>,
        markup: hotsheet_ticketing::store::AttachmentMarkup,
    ) -> Result<ApiTicket, ProviderError> {
        self.update_native_markup(native_id, attachment_id, expected_revision, markup)
    }

    fn delete_attachment(
        &self,
        native_id: &str,
        attachment_id: &str,
        _now: Timestamp,
    ) -> Result<ApiTicket, ProviderError> {
        self.delete_native_attachment(native_id, attachment_id)
    }

    fn close(
        &self,
        _: &str,
        _: Timestamp,
        _: CloseReason,
        _: Option<String>,
    ) -> Result<ApiTicket, ProviderError> {
        self.unsupported("close transitions require project workflow mapping")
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

    fn assign(
        &self,
        native_id: &str,
        _: Timestamp,
        assignees: Option<Vec<String>>,
        reviews: Vec<ReviewRequest>,
    ) -> Result<ApiTicket, ProviderError> {
        if !reviews.is_empty() {
            return self.unsupported("review_requests");
        }
        let assignees = assignees.unwrap_or_default();
        if assignees.len() > 1 {
            return self.unsupported("multiple assignees");
        }
        self.request("PUT",&self.endpoint(&format!("issue/{native_id}")),Some(&json!({"fields":{"assignee":assignees.first().map(|id|json!({"accountId":id})).unwrap_or(Value::Null)}})))?;
        self.get(native_id)
    }

    fn assign_current_user(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        validate_key(native_id)?;
        let response = self.request("GET", &self.endpoint("myself"), None)?;
        let user: JiraUser = self.json(response)?;
        self.request(
            "PUT",
            &self.endpoint(&format!("issue/{native_id}/assignee")),
            Some(&json!({"accountId": user.account_id})),
        )?;
        self.get(native_id)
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

    fn advisory_claims(
        &self,
        native_id: &str,
        now_unix_ms: i64,
        skew_allowance_ms: i64,
    ) -> Result<AdvisoryClaimProjection, ProviderError> {
        let ticket = self.claim_ticket_ref(native_id);
        let snapshot = self.claim_properties(native_id)?;
        let provider_now_ms = self.claim_provider_now(
            native_id,
            now_unix_ms,
            snapshot.date_ms,
            snapshot
                .events
                .iter()
                .any(|event| event.operation_id.starts_with("v2:")),
        )?;
        Ok(reconcile_claims(
            &ticket,
            &snapshot.events,
            provider_now_ms,
            skew_allowance_ms.min(MAX_CLOCK_SKEW_MS),
        ))
    }

    fn append_advisory_claim_event(
        &self,
        native_id: &str,
        event: &AdvisoryClaimEvent,
        now_unix_ms: i64,
        skew_allowance_ms: i64,
    ) -> Result<AdvisoryClaimProjection, ProviderError> {
        validate_key(native_id)?;
        let ticket = self.claim_ticket_ref(native_id);
        if !valid_write_event(event, &ticket, now_unix_ms) {
            return Err(ProviderError::Conflict {
                ticket: ticket.qualified(),
                message: "invalid advisory claim event".into(),
            });
        }
        let snapshot = self.claim_properties(native_id)?;
        let v2_write = event.operation_id.starts_with("v2:");
        let provider_now_ms = self.claim_provider_now(
            native_id,
            now_unix_ms,
            snapshot.date_ms,
            v2_write
                || snapshot
                    .events
                    .iter()
                    .any(|prior| prior.operation_id.starts_with("v2:")),
        )?;
        let mut before = reconcile_claims(
            &ticket,
            &snapshot.events,
            provider_now_ms,
            skew_allowance_ms.min(MAX_CLOCK_SKEW_MS),
        );
        if snapshot.events.iter().any(|prior| {
            prior.ticket == event.ticket
                && prior.worker == event.worker
                && prior.operation_id == event.operation_id
                && prior.kind == event.kind
        }) {
            return Ok(before);
        }
        if v2_write && !advisory_claim_v2::valid_write(event, provider_now_ms) {
            return Err(ProviderError::Conflict {
                ticket: ticket.qualified(),
                message: "v2 advisory claim is outside its provider-time horizon".into(),
            });
        }
        if !v2_write && matches!(event.kind, AdvisoryClaimEventKind::Claim { .. }) {
            return Err(ProviderError::Conflict {
                ticket: ticket.qualified(),
                message: "new Jira advisory claims require a v2 operation id".into(),
            });
        }
        let snapshot = self.prune_settled_claim_properties(
            native_id,
            snapshot,
            now_unix_ms,
            skew_allowance_ms,
        )?;
        let provider_now_ms = self.claim_provider_now(
            native_id,
            now_unix_ms,
            snapshot.date_ms,
            v2_write
                || snapshot
                    .events
                    .iter()
                    .any(|prior| prior.operation_id.starts_with("v2:")),
        )?;
        if !valid_write_event(event, &ticket, provider_now_ms)
            || (v2_write && !advisory_claim_v2::valid_write(event, provider_now_ms))
        {
            return Err(ProviderError::Conflict {
                ticket: ticket.qualified(),
                message: "advisory claim expired during Jira property cleanup".into(),
            });
        }
        before = reconcile_claims(
            &ticket,
            &snapshot.events,
            provider_now_ms,
            skew_allowance_ms.min(MAX_CLOCK_SKEW_MS),
        );
        if snapshot.events.iter().any(|prior| {
            prior.ticket == event.ticket
                && prior.worker == event.worker
                && prior.operation_id == event.operation_id
                && prior.kind == event.kind
        }) {
            return Ok(before);
        }
        if snapshot.total_keys == MAX_CLAIM_PROPERTIES {
            return self.unsupported("bounded advisory claim property capacity");
        }
        let allowed = match &event.kind {
            AdvisoryClaimEventKind::Claim { .. } => !before.conflicted && before.claims.is_empty(),
            AdvisoryClaimEventKind::Renew { expires_unix_ms } => {
                !before.conflicted
                    && before.claims.iter().any(|claim| {
                        claim.worker == event.worker
                            && claim.operation_id == event.operation_id
                            && *expires_unix_ms >= claim.expires_unix_ms
                    })
            }
            AdvisoryClaimEventKind::Release => snapshot.events.iter().any(|prior| {
                prior.worker == event.worker
                    && prior.operation_id == event.operation_id
                    && matches!(prior.kind, AdvisoryClaimEventKind::Claim { .. })
            }),
        };
        if !allowed {
            return Err(ProviderError::Conflict {
                ticket: ticket.qualified(),
                message: "advisory claim conflict; automatic handoff stopped".into(),
            });
        }
        let key = claim_property_key(event);
        self.request(
            "PUT",
            &self.endpoint(&format!("issue/{native_id}/properties/{key}")),
            Some(&serde_json::to_value(event).expect("claim event is serializable")),
        )?;
        self.advisory_claims(native_id, now_unix_ms, skew_allowance_ms)
    }
}

fn claim_property_key(event: &AdvisoryClaimEvent) -> String {
    let prefix = if event.operation_id.starts_with("v2:") {
        CLAIM_V2_PROPERTY_PREFIX
    } else {
        CLAIM_PROPERTY_PREFIX
    };
    let (kind, expiry) = match &event.kind {
        AdvisoryClaimEventKind::Claim { .. } => ('0', 0),
        AdvisoryClaimEventKind::Renew { expires_unix_ms } => ('1', (*expires_unix_ms).max(0)),
        AdvisoryClaimEventKind::Release => ('2', 0),
    };
    let mut event = event.clone();
    event.provider_order = 0;
    let digest = Sha256::digest(serde_json::to_vec(&event).expect("claim event is serializable"));
    format!("{prefix}{kind}.{expiry:020}.{digest:x}")
}

#[derive(Debug, Deserialize)]
struct JiraPropertyKeys {
    keys: Vec<JiraPropertyKey>,
}

#[derive(Debug, Deserialize)]
struct JiraPropertyKey {
    key: String,
}

#[derive(Debug, Deserialize)]
struct JiraPropertyValue {
    value: Value,
}

#[derive(Debug, Clone, Deserialize)]
struct JiraIssue {
    key: String,
    fields: JiraFields,
}
#[derive(Debug, Clone, Deserialize)]
struct JiraFields {
    summary: String,
    description: Option<Value>,
    status: JiraStatus,
    priority: Option<JiraNamed>,
    #[serde(rename = "issuetype")]
    issue_type: JiraNamed,
    #[serde(default)]
    labels: Vec<String>,
    assignee: Option<JiraUser>,
    created: String,
    updated: String,
    #[serde(rename = "resolutiondate")]
    resolution_date: Option<String>,
    /// Present on detail reads; search pages do not request it.
    #[serde(default)]
    attachment: Vec<attachments::JiraAttachment>,
}
#[derive(Debug, Clone, Deserialize)]
struct JiraStatus {
    #[serde(rename = "statusCategory")]
    status_category: JiraStatusCategory,
}
#[derive(Debug, Clone, Deserialize)]
struct JiraStatusCategory {
    key: String,
}
#[derive(Debug, Clone, Deserialize)]
struct JiraNamed {
    name: String,
}
#[derive(Debug, Clone, Deserialize)]
struct JiraUser {
    #[serde(rename = "accountId")]
    account_id: String,
}
#[derive(Debug, Deserialize)]
struct JiraSearch {
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
    #[serde(rename = "isLast", default)]
    is_last: bool,
    issues: Vec<JiraIssue>,
}
#[derive(Debug, Deserialize)]
struct JiraChangelog {
    #[serde(default)]
    values: Vec<JiraHistory>,
    #[serde(rename = "isLast", default = "default_true")]
    is_last: bool,
}
fn default_true() -> bool {
    true
}
#[derive(Debug, Deserialize)]
struct JiraHistory {
    created: String,
    #[serde(default)]
    items: Vec<JiraHistoryItem>,
}
#[derive(Debug, Deserialize)]
struct JiraHistoryItem {
    field: String,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
}
#[derive(Debug, Deserialize)]
struct JiraStatusEntry {
    id: String,
    #[serde(rename = "statusCategory")]
    status_category: JiraStatusCategory,
}

#[derive(Debug, Deserialize)]
struct JiraComments {
    comments: Vec<JiraComment>,
    /// Total comments on the issue; absent from minimal responses.
    #[serde(default)]
    total: Option<usize>,
}
#[derive(Debug, Clone, Deserialize)]
struct JiraComment {
    id: String,
    body: Value,
    created: String,
    #[serde(default)]
    updated: Option<String>,
}
#[derive(Debug, Deserialize)]
struct JiraCreated {
    key: String,
}

/// Native JQL pushdown (HS2-5XXM4P). Every clause selects a superset of the rows the
/// Hot Sheet filter keeps, so the exact client-side filter still decides membership
/// while Jira stops returning issues that can never match. Only predicates whose
/// mapping is total and locale-independent are pushed: status category ids (`3`
/// done, `4` in progress) and labels. Text, category, priority, assignee, and date
/// bounds stay client-side because JQL stemming, unknown-value errors, unmapped
/// priority names, and timezone-relative dates could otherwise drop real matches. The one
/// date clause is the widened `updated` lower bound below.
fn native_filter(query: &TicketQuery, up_next_label: &str) -> String {
    let mut clauses = Vec::new();
    // HS2-6QJ59C: JQL reads a date in the Jira user's own time zone, which is unknown
    // here, so the pushed bound is the UTC date a day earlier: a superset in any zone.
    if let Some(after) = query
        .updated_after
        .as_deref()
        .and_then(crate::native_time::jql_lower_date)
    {
        clauses.push(format!("updated >= \"{after}\""));
    }
    match query.status {
        None => {}
        Some(Status::Completed) => clauses.push("statusCategory = 3".into()),
        Some(Status::Started) => clauses.push("statusCategory = 4".into()),
        Some(Status::NotStarted) => clauses.push("statusCategory not in (3, 4)".into()),
        // Trash is a label over any workflow status (HS2-73Z1R8).
        Some(Status::Deleted) => clauses.push(format!("labels = \"{}\"", trash::TRASH_LABEL)),
        // No Jira issue maps to any other Hot Sheet status.
        Some(_) => clauses.push("statusCategory = 3 AND statusCategory != 3".into()),
    }
    match (query.open_only, query.closed) {
        (_, Some(true)) if query.open_only => {
            clauses.push("statusCategory = 3 AND statusCategory != 3".into())
        }
        (_, Some(true)) => clauses.push("statusCategory = 3".into()),
        (true, _) | (_, Some(false)) => clauses.push("statusCategory != 3".into()),
        _ => {}
    }
    if query.collection == Some(TicketCollection::Trash) {
        clauses.push(format!("labels = \"{}\"", trash::TRASH_LABEL));
    }
    for tag in &query.tags {
        clauses.push(format!("labels = \"{}\"", jql_escape(tag)));
    }
    // HS2-W95F5Z: the bounded queue read asks Jira only for the source's Up Next label on
    // issues that are not done; Trash and exact matching stay with the client-side filter.
    if query.up_next_only {
        clauses.push(format!("labels = \"{}\"", jql_escape(up_next_label)));
        if !clauses.iter().any(|clause| clause == "statusCategory != 3") {
            clauses.push("statusCategory != 3".into());
        }
    }
    clauses
        .into_iter()
        .map(|clause| format!(" AND {clause}"))
        .collect()
}

fn jql_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn capabilities(groups: bool) -> ProviderCapabilities {
    ProviderCapabilities {
        native_store: false,
        // HS2-PQ4A2C: through `hs-group:<id>` labels when the connection turns them on.
        groups,
        create: true,
        update: true,
        close: false,
        notes: true,
        note_kind_edit: false,
        note_response_link: false,
        note_edit: false,
        note_delete: false,
        // Native issue attachments plus per-attachment Hot Sheet metadata properties
        // (HS2-KE18XX). Jira can delete but not rename, so it reports
        // `attachment_delete` without the all-or-nothing `attachment_edit` (HS2-51ADSG).
        attachments: true,
        attachment_edit: false,
        attachment_delete: true,
        attachment_crop: true,
        assignment: true,
        review_requests: false,
        dependencies: false,
        // The source's Up Next label (HS2-W95F5Z).
        up_next: true,
        close_reasons: false,
        claims: false,
        advisory_claims: true,
        atomic_batch: false,
        not_working_report: false,
        // Note confidence round-trips through the Hot Sheet comment trailer (HS2-5YNASC).
        note_confidence: true,
        ai_feedback: false,
        offline_mutation: false,
        write_behind: true,
        history: true,
        // HS2-SGQ183: no authenticated host subscription is implemented yet.
        watch: false,
        provider_idempotency: false,
        query_fields: [
            "status",
            "priority",
            "up_next",
            "category",
            "tags",
            "assignee",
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
pub(crate) fn validate_key(value: &str) -> Result<(), ProviderError> {
    if value.is_empty()
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Err(ProviderError::InvalidNativeId {
            provider: "jira",
            id: value.into(),
        })
    } else {
        Ok(())
    }
}
fn response_message(body: &str) -> String {
    http_failure::response_message(ProviderHttpPolicy::Jira, body)
}
fn parse_priority(value: &str) -> Option<Priority> {
    common::parse_priority(ProviderHttpPolicy::Jira, value)
}
fn priority_name(value: Priority) -> &'static str {
    common::priority_name(ProviderHttpPolicy::Jira, value)
}
fn text_to_adf(text: &str) -> Value {
    json!({"type":"doc","version":1,"content":text.split('\n').map(|line|json!({"type":"paragraph","content":if line.is_empty(){vec![]}else{vec![json!({"type":"text","text":line})]}})).collect::<Vec<_>>()})
}
fn adf_to_text(value: Option<&Value>) -> String {
    fn collect(value: &Value, out: &mut Vec<String>) {
        if value.get("type").and_then(Value::as_str) == Some("text")
            && let Some(text) = value.get("text").and_then(Value::as_str)
        {
            out.push(text.into())
        }
        if value.get("type").and_then(Value::as_str) == Some("paragraph") && !out.is_empty() {
            out.push("\n".into())
        }
        if let Some(content) = value.get("content").and_then(Value::as_array) {
            for child in content {
                collect(child, out)
            }
        }
    }
    let mut out = Vec::new();
    if let Some(value) = value {
        collect(value, &mut out)
    }
    out.concat().trim_end_matches('\n').into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_sync::LockExt;
    use std::collections::{BTreeMap, HashMap, VecDeque};
    use std::sync::Mutex;

    type RecordedRequest = (String, String, Vec<(String, String)>, Option<Value>);

    #[derive(Default)]
    struct Fake {
        responses: Mutex<VecDeque<HttpResponse>>,
        requests: Mutex<Vec<RecordedRequest>>,
    }
    impl HttpTransport for Fake {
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
                    .map(|(k, v)| ((*k).into(), v.clone()))
                    .collect(),
                body.cloned(),
            ));
            self.responses
                .lock_or_recover()
                .pop_front()
                .ok_or_else(|| "unexpected request".into())
        }
    }
    fn response(status: u16, body: Value) -> HttpResponse {
        let mut headers = HashMap::new();
        headers.insert(
            "date".into(),
            time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc2822)
                .unwrap(),
        );
        HttpResponse {
            status,
            headers,
            body: body.to_string(),
        }
    }
    fn issue(key: &str, title: &str) -> Value {
        json!({"key":key,"fields":{"summary":title,"description":text_to_adf("line one\nline two"),"status":{"statusCategory":{"key":"indeterminate"}},"priority":{"name":"High"},"issuetype":{"name":"Bug"},"labels":["customer"],"assignee":{"accountId":"acct-1"},"created":"2026-08-26T00:00:00Z","updated":"2026-08-26T00:01:00Z","resolutiondate":null}})
    }
    fn provider<T: HttpTransport + 'static>(fake: Arc<T>) -> JiraProvider {
        JiraProvider::new(
            JiraConfig {
                connection_id: "jira-eng".into(),
                project_key: "ENG".into(),
                base_url: "https://jira.test".into(),
                email: "dev@example.com".into(),
                api_root: None,
                token: "token".into(),
                default: false,
                up_next_label: "up-next".into(),
                group_labels: false,
            },
            fake,
        )
    }

    fn status_draft(status: Status) -> ProviderDraft {
        ProviderDraft {
            group: None,
            title: "Initial status".into(),
            category: "task".into(),
            priority: Priority::Default,
            status,
            details: String::new(),
            tags: vec![],
            up_next: false,
            blocked_by: vec![],
            transfer: None,
            created_by: None,
            due_on: None,
            milestone: None,
        }
    }

    /// HS2-3B895S: Jira maps no workflow transitions, so a non-default initial status is
    /// refused before any request instead of silently creating a Not Started issue.
    #[test]
    fn hs2_3b895s_jira_create_refuses_unrepresentable_initial_status() {
        let ctx = || MutationContext {
            now: Timestamp::new("x"),
            generated_id: hotsheet_model::Ulid::new(),
        };
        for status in [Status::Started, Status::Backlog] {
            let fake = Arc::new(Fake::default());
            let refused = provider(fake.clone()).create(ctx(), status_draft(status));
            assert!(
                matches!(
                    refused,
                    Err(ProviderError::Unsupported {
                        capability: "initial workflow status",
                        ..
                    })
                ),
                "{status:?}: {refused:?}"
            );
            assert!(fake.requests.lock_or_recover().is_empty(), "{status:?}");
        }
        let mut created = issue("ENG-5", "Initial status");
        created["fields"]["status"] = json!({"statusCategory":{"key":"new"}});
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(201, json!({"key":"ENG-5"})),
                    response(200, created),
                    response(200, json!({"total":0,"comments":[]})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let ticket = provider(fake.clone())
            .create(ctx(), status_draft(Status::NotStarted))
            .unwrap();
        assert_eq!(ticket.status, Status::NotStarted);
        assert_eq!(fake.requests.lock_or_recover()[0].0, "POST");
    }

    #[test]
    fn hs2_2yam7f_malformed_jira_json_remains_a_conflict() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![HttpResponse {
                    status: 200,
                    headers: HashMap::new(),
                    body: "not-json".into(),
                }]
                .into(),
            ),
            requests: Mutex::new(Vec::new()),
        });
        assert!(matches!(
            provider(fake).issue("ENG-1"),
            Err(ProviderError::Conflict { message, .. })
                if message.starts_with("invalid Jira response:")
        ));
    }

    fn claim_event(worker: &str, op: &str, kind: AdvisoryClaimEventKind) -> AdvisoryClaimEvent {
        AdvisoryClaimEvent {
            ticket: TicketRef {
                connection_id: "jira-eng".into(),
                native_id: "ENG-9".into(),
            },
            worker: worker.into(),
            operation_id: op.into(),
            provider_order: 0,
            kind,
        }
    }

    /// Stateful synthetic Jira issue-property transport for deletion/replay
    /// sequences. The clock is injected so the 24-hour boundary is exact.
    struct ClaimStateFake {
        properties: Mutex<BTreeMap<String, Value>>,
        clock_ms: Mutex<i64>,
        delete_attempts: Mutex<usize>,
        fail_delete_at: Mutex<Option<usize>>,
        race_delete_at: Mutex<Option<usize>>,
        fail_readback_once: Mutex<bool>,
        requests: Mutex<Vec<(String, String)>>,
    }

    impl ClaimStateFake {
        fn new(clock_ms: i64, events: &[AdvisoryClaimEvent], unrelated: usize) -> Self {
            let mut properties = BTreeMap::new();
            for event in events {
                properties.insert(
                    claim_property_key(event),
                    serde_json::to_value(event).unwrap(),
                );
            }
            for index in 0..unrelated {
                properties.insert(format!("other.{index}"), json!({"synthetic":true}));
            }
            Self {
                properties: Mutex::new(properties),
                clock_ms: Mutex::new(clock_ms),
                delete_attempts: Mutex::new(0),
                fail_delete_at: Mutex::new(None),
                race_delete_at: Mutex::new(None),
                fail_readback_once: Mutex::new(false),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn response(&self, status: u16, body: Value) -> HttpResponse {
            let date = time::OffsetDateTime::from_unix_timestamp_nanos(
                *self.clock_ms.lock_or_recover() as i128 * 1_000_000,
            )
            .unwrap()
            .format(&time::format_description::well_known::Rfc2822)
            .unwrap();
            HttpResponse {
                status,
                headers: HashMap::from([("date".into(), date)]),
                body: body.to_string(),
            }
        }
    }

    impl HttpTransport for ClaimStateFake {
        fn request(
            &self,
            method: &str,
            url: &str,
            _: &[(&str, String)],
            body: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            let path = url
                .split("/issue/ENG-9/properties")
                .nth(1)
                .ok_or("unexpected synthetic Jira URL")?;
            self.requests
                .lock_or_recover()
                .push((method.into(), path.into()));
            match (method, path) {
                ("GET", "") => {
                    if *self.delete_attempts.lock_or_recover() > 0 {
                        let mut fail = self.fail_readback_once.lock_or_recover();
                        if *fail {
                            *fail = false;
                            return Err("synthetic post-DELETE readback interruption".into());
                        }
                    }
                    let keys = self
                        .properties
                        .lock_or_recover()
                        .keys()
                        .map(|key| json!({"key":key}))
                        .collect::<Vec<_>>();
                    Ok(self.response(200, json!({"keys":keys})))
                }
                ("GET", key) => {
                    let key = key.strip_prefix('/').ok_or("missing property key")?;
                    let value = self
                        .properties
                        .lock_or_recover()
                        .get(key)
                        .cloned()
                        .ok_or("missing synthetic property")?;
                    Ok(self.response(200, json!({"key":key,"value":value})))
                }
                ("PUT", key) => {
                    let key = key.strip_prefix('/').ok_or("missing property key")?;
                    self.properties
                        .lock_or_recover()
                        .insert(key.into(), body.ok_or("missing property body")?.clone());
                    Ok(self.response(201, json!({})))
                }
                ("DELETE", key) => {
                    let key = key.strip_prefix('/').ok_or("missing property key")?;
                    let attempt = {
                        let mut count = self.delete_attempts.lock_or_recover();
                        *count += 1;
                        *count
                    };
                    {
                        let mut failure = self.fail_delete_at.lock_or_recover();
                        if *failure == Some(attempt) {
                            *failure = None;
                            return Err("synthetic DELETE transport interruption".into());
                        }
                    }
                    self.properties.lock_or_recover().remove(key);
                    {
                        let mut race = self.race_delete_at.lock_or_recover();
                        if *race == Some(attempt) {
                            *race = None;
                            return Ok(self.response(404, json!({"error":"already removed"})));
                        }
                    }
                    Ok(self.response(204, json!({})))
                }
                _ => Err("unexpected synthetic Jira property request".into()),
            }
        }
    }

    fn v2_event(issued: i64, nonce: &str, kind: AdvisoryClaimEventKind) -> AdvisoryClaimEvent {
        claim_event("worker-a", &format!("v2:{issued:013}:{nonce}"), kind)
    }

    #[test]
    fn hs2_htyzag_prunes_only_fenced_v2_keys_and_preserves_v1_and_live_worker() {
        let now = 1_800_000_000_000;
        let old = now - advisory_claim_v2::RECLAIM_AFTER_ISSUE_MS - 1000;
        let old_claim = v2_event(
            old,
            "0000000000000001",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: old + advisory_claim_v2::MAX_OPERATION_HORIZON_MS,
            },
        );
        let old_renew = v2_event(
            old,
            "0000000000000001",
            AdvisoryClaimEventKind::Renew {
                expires_unix_ms: old + advisory_claim_v2::MAX_OPERATION_HORIZON_MS,
            },
        );
        let old_release = v2_event(old, "0000000000000001", AdvisoryClaimEventKind::Release);
        let legacy_claim = claim_event(
            "legacy-worker",
            "legacy-op",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 60_000,
            },
        );
        let legacy_release = claim_event(
            "legacy-worker",
            "legacy-op",
            AdvisoryClaimEventKind::Release,
        );
        let current_operation = format!("v2:{now:013}:0000000000000002");
        let current = claim_event(
            "worker-b",
            &current_operation,
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 60_000,
            },
        );
        let current_renew = claim_event(
            "worker-b",
            &current_operation,
            AdvisoryClaimEventKind::Renew {
                expires_unix_ms: now + 90_000,
            },
        );
        let release = claim_event(
            "worker-b",
            &current_operation,
            AdvisoryClaimEventKind::Release,
        );
        let fake = Arc::new(ClaimStateFake::new(
            now,
            &[
                old_claim.clone(),
                old_renew.clone(),
                old_release.clone(),
                legacy_claim.clone(),
                legacy_release.clone(),
                current.clone(),
                current_renew.clone(),
            ],
            993,
        ));
        assert_eq!(fake.properties.lock_or_recover().len(), 1000);
        let projection = provider(fake.clone())
            .append_advisory_claim_event("ENG-9", &release, now, MAX_CLOCK_SKEW_MS)
            .unwrap();
        assert!(!projection.conflicted);
        assert!(projection.claims.is_empty());
        let properties = fake.properties.lock_or_recover();
        for old_event in [&old_claim, &old_renew, &old_release] {
            assert!(!properties.contains_key(&claim_property_key(old_event)));
        }
        for retained in [
            &legacy_claim,
            &legacy_release,
            &current,
            &current_renew,
            &release,
        ] {
            assert!(properties.contains_key(&claim_property_key(retained)));
        }
        assert_eq!(properties.len(), 998);
    }

    #[test]
    fn hs2_htyzag_partial_delete_and_concurrent_404_retry_safely() {
        let now = 1_800_000_000_000;
        let old = now - advisory_claim_v2::RECLAIM_AFTER_ISSUE_MS - 1000;
        let old_claim = v2_event(
            old,
            "0000000000000003",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: old + advisory_claim_v2::MAX_OPERATION_HORIZON_MS,
            },
        );
        let old_release = v2_event(old, "0000000000000003", AdvisoryClaimEventKind::Release);
        let new_claim = v2_event(
            now,
            "0000000000000004",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 60_000,
            },
        );
        let fake = Arc::new(ClaimStateFake::new(
            now,
            &[old_claim.clone(), old_release.clone()],
            0,
        ));
        *fake.fail_delete_at.lock_or_recover() = Some(2);
        assert!(
            provider(fake.clone())
                .append_advisory_claim_event("ENG-9", &new_claim, now, 0)
                .is_err()
        );
        assert_eq!(fake.properties.lock_or_recover().len(), 1);
        assert!(
            !fake
                .properties
                .lock_or_recover()
                .contains_key(&claim_property_key(&new_claim))
        );
        *fake.race_delete_at.lock_or_recover() = Some(3);
        assert!(
            provider(fake.clone())
                .append_advisory_claim_event("ENG-9", &new_claim, now, 0)
                .is_err()
        );
        assert!(fake.properties.lock_or_recover().is_empty());
        let result = provider(fake.clone())
            .append_advisory_claim_event("ENG-9", &new_claim, now, 0)
            .unwrap();
        assert_eq!(result.claims.len(), 1);
        fake.properties.lock_or_recover().insert(
            claim_property_key(&old_claim),
            serde_json::to_value(&old_claim).unwrap(),
        );
        assert!(
            provider(fake.clone())
                .advisory_claims("ENG-9", now, MAX_CLOCK_SKEW_MS)
                .unwrap()
                .claims
                .iter()
                .all(|claim| claim.operation_id == new_claim.operation_id)
        );
    }

    #[test]
    fn hs2_htyzag_capacity_and_malformed_metadata_fail_before_delete_or_put() {
        let now = 1_800_000_000_000;
        let current = v2_event(
            now,
            "0000000000000005",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 60_000,
            },
        );
        let release = v2_event(now, "0000000000000005", AdvisoryClaimEventKind::Release);
        let full = Arc::new(ClaimStateFake::new(
            now,
            std::slice::from_ref(&current),
            999,
        ));
        assert!(matches!(
            provider(full.clone()).append_advisory_claim_event("ENG-9", &release, now, 0),
            Err(ProviderError::Unsupported { .. })
        ));
        assert_eq!(full.properties.lock_or_recover().len(), 1000);
        assert!(
            full.requests
                .lock_or_recover()
                .iter()
                .all(|(method, _)| method == "GET")
        );

        let malformed = Arc::new(ClaimStateFake::new(now, &[], 0));
        malformed.properties.lock_or_recover().insert(
            format!("{CLAIM_PROPERTY_PREFIX}0.00000000000000000000.bad"),
            json!({"broken":true}),
        );
        assert!(
            provider(malformed.clone())
                .append_advisory_claim_event("ENG-9", &current, now, 0)
                .is_err()
        );
        assert!(
            malformed
                .requests
                .lock_or_recover()
                .iter()
                .all(|(method, _)| method == "GET")
        );
    }

    #[test]
    fn hs2_htyzag_reclaim_boundary_and_clock_rollback_do_not_delete() {
        let now = 1_800_000_000_000;
        let just_too_new = now - advisory_claim_v2::RECLAIM_AFTER_ISSUE_MS + 1;
        let old_claim = v2_event(
            just_too_new,
            "0000000000000006",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: just_too_new + advisory_claim_v2::MAX_OPERATION_HORIZON_MS,
            },
        );
        let new_claim = v2_event(
            now,
            "0000000000000007",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 60_000,
            },
        );
        let fake = Arc::new(ClaimStateFake::new(
            now,
            std::slice::from_ref(&old_claim),
            0,
        ));
        provider(fake.clone())
            .append_advisory_claim_event("ENG-9", &new_claim, now, 0)
            .unwrap();
        assert!(
            fake.properties
                .lock_or_recover()
                .contains_key(&claim_property_key(&old_claim))
        );
        assert!(
            fake.requests
                .lock_or_recover()
                .iter()
                .all(|(method, _)| method != "DELETE")
        );

        let later = now + 61_000;
        let another = v2_event(
            later,
            "0000000000000008",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: later + 60_000,
            },
        );
        let before = fake.requests.lock_or_recover().len();
        assert!(matches!(
            provider(fake.clone()).append_advisory_claim_event("ENG-9", &another, later, 0),
            Err(ProviderError::Conflict { .. })
        ));
        assert!(
            fake.requests.lock_or_recover()[before..]
                .iter()
                .all(|(method, _)| method == "GET")
        );
    }

    #[test]
    fn hs2_htyzag_readback_failure_stops_write_and_retry_recovers() {
        let now = 1_800_000_000_000;
        let old = now - advisory_claim_v2::RECLAIM_AFTER_ISSUE_MS;
        let old_claim = v2_event(
            old,
            "0000000000000009",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: old + advisory_claim_v2::MAX_OPERATION_HORIZON_MS,
            },
        );
        let new_claim = v2_event(
            now,
            "0000000000000010",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 60_000,
            },
        );
        let fake = Arc::new(ClaimStateFake::new(now, &[old_claim], 0));
        *fake.fail_readback_once.lock_or_recover() = true;
        assert!(
            provider(fake.clone())
                .append_advisory_claim_event("ENG-9", &new_claim, now, 0)
                .is_err()
        );
        assert!(fake.properties.lock_or_recover().is_empty());
        assert!(
            fake.requests
                .lock_or_recover()
                .iter()
                .all(|(method, _)| method != "PUT")
        );
        assert_eq!(
            provider(fake.clone())
                .append_advisory_claim_event("ENG-9", &new_claim, now, 0)
                .unwrap()
                .claims
                .len(),
            1
        );
    }

    #[test]
    fn hs2_htyzag_hourly_settled_operations_keep_a_bounded_rolling_count() {
        let start = 1_800_000_000_000;
        let fake = Arc::new(ClaimStateFake::new(start, &[], 100));
        let jira = provider(fake.clone());
        let mut peak = 0;
        for hour in 0..50 {
            let now = start + hour * 3_600_000;
            *fake.clock_ms.lock_or_recover() = now;
            let nonce = format!("{hour:016}");
            let claim = v2_event(
                now,
                &nonce,
                AdvisoryClaimEventKind::Claim {
                    expires_unix_ms: now + 60_000,
                },
            );
            let release = v2_event(now, &nonce, AdvisoryClaimEventKind::Release);
            jira.append_advisory_claim_event("ENG-9", &claim, now, 0)
                .unwrap();
            jira.append_advisory_claim_event("ENG-9", &release, now, 0)
                .unwrap();
            peak = peak.max(fake.properties.lock_or_recover().len());
        }
        assert!(peak <= 152, "rolling 24h+2m count was {peak}");
        assert!(fake.properties.lock_or_recover().len() <= 152);
    }

    #[test]
    fn hs2_pqc1fj_jira_issue_properties_claim_and_reconcile_in_both_key_orders() {
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        let first = claim_event(
            "worker-a",
            &format!("v2:{now:013}:0123456789abcdef"),
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 5000,
            },
        );
        let second = claim_event(
            "worker-b",
            &format!("v2:{now:013}:fedcba9876543210"),
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 5000,
            },
        );
        let mut observed_orders = Vec::new();
        for (a, b) in [(first.clone(), second.clone()), (second, first)] {
            let key_a = claim_property_key(&a);
            let key_b = claim_property_key(&b);
            observed_orders.push(key_a < key_b);
            let mut properties = [(key_a, a.clone()), (key_b, b)];
            properties.sort_by(|left, right| left.0.cmp(&right.0));
            let fake = Arc::new(Fake {
                responses: Mutex::new(
                    vec![
                        response(200, json!({"keys":[]})),
                        response(201, json!({})),
                        response(
                            200,
                            json!({"keys":[{"key": &properties[1].0},{"key": &properties[0].0}]}),
                        ),
                        response(
                            200,
                            json!({"key": &properties[0].0,"value": &properties[0].1}),
                        ),
                        response(
                            200,
                            json!({"key": &properties[1].0,"value": &properties[1].1}),
                        ),
                    ]
                    .into(),
                ),
                ..Default::default()
            });
            let projection = provider(fake.clone())
                .append_advisory_claim_event("ENG-9", &a, now, 0)
                .unwrap();
            assert!(projection.conflicted);
            assert_eq!(projection.claims.len(), 2);
            let requests = fake.requests.lock_or_recover();
            assert_eq!(requests[1].0, "PUT");
            assert_eq!(requests[1].3, Some(serde_json::to_value(&a).unwrap()));
            assert!(
                requests[3]
                    .1
                    .ends_with(&format!("/properties/{}", properties[0].0))
            );
            assert!(
                requests[4]
                    .1
                    .ends_with(&format!("/properties/{}", properties[1].0))
            );
            assert!(
                requests
                    .iter()
                    .all(|request| !request.1.contains("/comment"))
            );
        }
        assert_ne!(observed_orders[0], observed_orders[1]);
    }

    #[test]
    fn hs2_bpkm76_jira_property_scan_fails_closed_on_damage_and_bound() {
        let bad_key = format!("{CLAIM_PROPERTY_PREFIX}0.00000000000000000000.bad");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":bad_key}]})),
                    response(200, json!({"key":bad_key,"value":{"broken":true}})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake).advisory_claims("ENG-9", 1000, 0),
            Err(ProviderError::Conflict { .. })
        ));
        let keys = (0..=MAX_CLAIM_PROPERTIES)
            .map(|i| json!({"key":format!("other.{i}")}))
            .collect::<Vec<_>>();
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![response(200, json!({"keys":keys}))].into()),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake).advisory_claims("ENG-9", 1000, 0),
            Err(ProviderError::Unsupported { .. })
        ));
    }

    #[test]
    fn hs2_bpkm76_jira_conflict_can_be_resolved_by_owning_release() {
        let a = claim_event(
            "worker-a",
            "op-a",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: 5000,
            },
        );
        let b = claim_event(
            "worker-b",
            "op-b",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: 5000,
            },
        );
        let release = claim_event("worker-a", "op-a", AdvisoryClaimEventKind::Release);
        let ka = claim_property_key(&a);
        let kb = claim_property_key(&b);
        let kr = claim_property_key(&release);
        let listing = json!({"keys":[{"key":ka},{"key":kb}]});
        let after = json!({"keys":[{"key":ka},{"key":kb},{"key":kr}]});
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, listing),
                    response(200, json!({"value":a})),
                    response(200, json!({"value":b})),
                    response(204, json!({})),
                    response(200, after),
                    response(200, json!({"value":a})),
                    response(200, json!({"value":b})),
                    response(200, json!({"value":release})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let projection = provider(fake)
            .append_advisory_claim_event("ENG-9", &release, 1000, 0)
            .unwrap();
        assert!(!projection.conflicted);
        assert_eq!(projection.claims.len(), 1);
        assert_eq!(projection.claims[0].worker, "worker-b");
    }

    #[test]
    fn hs2_bpkm76_jira_renew_requires_existing_live_owned_claim() {
        let renew = claim_event(
            "worker-a",
            "op-a",
            AdvisoryClaimEventKind::Renew {
                expires_unix_ms: 5000,
            },
        );
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![response(200, json!({"keys":[]}))].into()),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake.clone()).append_advisory_claim_event("ENG-9", &renew, 1000, 0),
            Err(ProviderError::Conflict { .. })
        ));
        assert_eq!(fake.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn hs2_bpkm76_jira_exact_claim_retry_reads_without_rewriting() {
        let claim = claim_event(
            "worker-a",
            "op-a",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: 5000,
            },
        );
        let key = claim_property_key(&claim);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":key}]})),
                    response(200, json!({"value":claim})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let projection = provider(fake.clone())
            .append_advisory_claim_event("ENG-9", &claim, 1000, 0)
            .unwrap();
        assert_eq!(projection.claims.len(), 1);
        assert!(
            fake.requests
                .lock_or_recover()
                .iter()
                .all(|request| request.0 == "GET")
        );
    }

    #[test]
    fn hs2_0qeprw_new_legacy_claim_is_refused_but_exact_retry_survives() {
        let legacy = claim_event(
            "worker-a",
            "legacy-op",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: 5000,
            },
        );
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![response(200, json!({"keys":[]}))].into()),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake.clone()).append_advisory_claim_event("ENG-9", &legacy, 1000, 0),
            Err(ProviderError::Conflict { .. })
        ));
        assert!(
            fake.requests
                .lock_or_recover()
                .iter()
                .all(|call| call.0 == "GET")
        );

        let key = claim_property_key(&legacy);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":key}]})),
                    response(200, json!({"value":legacy})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        assert_eq!(
            provider(fake.clone())
                .append_advisory_claim_event("ENG-9", &legacy, 1000, 0)
                .unwrap()
                .claims
                .len(),
            1
        );
        assert!(
            fake.requests
                .lock_or_recover()
                .iter()
                .all(|call| call.0 == "GET")
        );
    }

    #[test]
    fn hs2_0qeprw_delayed_v2_claim_replays_within_its_horizon() {
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        let issued = now - 5 * 60_000;
        let claim = claim_event(
            "worker-a",
            &format!("v2:{issued:013}:0123456789abcdef"),
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 5 * 60_000,
            },
        );
        let key = claim_property_key(&claim);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[]})),
                    response(201, json!({})),
                    response(200, json!({"keys":[{"key":key}]})),
                    response(200, json!({"key":key,"value":claim})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let projection = provider(fake.clone())
            .append_advisory_claim_event("ENG-9", &claim, now, MAX_CLOCK_SKEW_MS)
            .unwrap();
        assert_eq!(projection.claims.len(), 1);
        assert_eq!(fake.requests.lock_or_recover()[1].0, "PUT");
    }

    #[test]
    fn hs2_0qeprw_late_v2_write_is_inert_after_the_fixed_horizon() {
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        let issued = now - advisory_claim_v2::MAX_OPERATION_HORIZON_MS - MAX_CLOCK_SKEW_MS;
        let delayed = claim_event(
            "worker-a",
            &format!("v2:{issued:013}:0123456789abcdef"),
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: issued + advisory_claim_v2::MAX_OPERATION_HORIZON_MS,
            },
        );
        let key = claim_property_key(&delayed);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":key}]})),
                    response(200, json!({"value":delayed})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let result = provider(fake)
            .advisory_claims("ENG-9", now, MAX_CLOCK_SKEW_MS)
            .unwrap();
        assert!(!result.conflicted);
        assert!(result.claims.is_empty());
    }

    #[test]
    fn hs2_0qeprw_v2_needs_provider_time_and_rejects_rollback() {
        assert!(
            time::OffsetDateTime::parse(
                "Fri, 15 Jan 2027 08:00:00 GMT",
                &time::format_description::well_known::Rfc2822,
            )
            .is_ok()
        );
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        let claim = claim_event(
            "worker-a",
            &format!("v2:{now:013}:0123456789abcdef"),
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now + 5000,
            },
        );
        let key = claim_property_key(&claim);
        let mut no_date = response(200, json!({"keys":[{"key":key}]}));
        no_date.headers.clear();
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![no_date, response(200, json!({"value":claim}))].into()),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake).advisory_claims("ENG-9", now, MAX_CLOCK_SKEW_MS),
            Err(ProviderError::Conflict { .. })
        ));
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":key}]})),
                    response(200, json!({"value":claim})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake).advisory_claims(
                "ENG-9",
                now - MAX_CLOCK_SKEW_MS - 1000,
                MAX_CLOCK_SKEW_MS
            ),
            Err(ProviderError::Conflict { .. })
        ));
    }

    #[test]
    fn hs2_0qeprw_stale_v2_key_cannot_hide_malformed_body() {
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        let issued = now - advisory_claim_v2::MAX_OPERATION_HORIZON_MS - MAX_CLOCK_SKEW_MS;
        let old = claim_event(
            "worker-a",
            &format!("v2:{issued:013}:0123456789abcdef"),
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: issued + advisory_claim_v2::MAX_OPERATION_HORIZON_MS,
            },
        );
        let key = claim_property_key(&old);
        let mut damaged = serde_json::to_value(&old).unwrap();
        damaged["worker"] = json!("different-worker");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":key}]})),
                    response(200, json!({"value":damaged})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake).advisory_claims("ENG-9", now, MAX_CLOCK_SKEW_MS),
            Err(ProviderError::Conflict { .. })
        ));
    }

    #[test]
    fn hs2_0qeprw_mixed_v1_v2_read_uses_earlier_checked_clock() {
        let date_now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        let local_now = date_now - 59_000;
        let old_issued =
            local_now - advisory_claim_v2::MAX_OPERATION_HORIZON_MS - MAX_CLOCK_SKEW_MS;
        let old_v2 = claim_event(
            "worker-old",
            &format!("v2:{old_issued:013}:0123456789abcdef"),
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: old_issued + advisory_claim_v2::MAX_OPERATION_HORIZON_MS,
            },
        );
        let legacy = claim_event(
            "worker-live",
            "legacy-op",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: local_now - 1000,
            },
        );
        let old_key = claim_property_key(&old_v2);
        let legacy_key = claim_property_key(&legacy);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":old_key},{"key":legacy_key}]})),
                    response(200, json!({"value":legacy})),
                    response(200, json!({"value":old_v2})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let projection = provider(fake)
            .advisory_claims("ENG-9", local_now, MAX_CLOCK_SKEW_MS)
            .unwrap();
        assert!(!projection.conflicted);
        assert_eq!(projection.claims.len(), 1);
        assert_eq!(projection.claims[0].worker, "worker-live");
    }

    #[test]
    fn hs2_bpkm76_jira_renew_cannot_shorten_or_change_owner() {
        let claim = claim_event(
            "worker-a",
            "op-a",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: 7000,
            },
        );
        let key = claim_property_key(&claim);
        for renew in [
            claim_event(
                "worker-a",
                "op-a",
                AdvisoryClaimEventKind::Renew {
                    expires_unix_ms: 6000,
                },
            ),
            claim_event(
                "worker-b",
                "op-a",
                AdvisoryClaimEventKind::Renew {
                    expires_unix_ms: 8000,
                },
            ),
        ] {
            let fake = Arc::new(Fake {
                responses: Mutex::new(
                    vec![
                        response(200, json!({"keys":[{"key":key}]})),
                        response(200, json!({"value":claim})),
                    ]
                    .into(),
                ),
                ..Default::default()
            });
            assert!(matches!(
                provider(fake.clone()).append_advisory_claim_event("ENG-9", &renew, 1000, 0),
                Err(ProviderError::Conflict { .. })
            ));
            assert!(
                fake.requests
                    .lock_or_recover()
                    .iter()
                    .all(|request| request.0 == "GET")
            );
        }
    }

    #[test]
    fn hs2_bpkm76_jira_release_retry_is_idempotent_and_foreign_release_refused() {
        let claim = claim_event(
            "worker-a",
            "op-a",
            AdvisoryClaimEventKind::Claim {
                expires_unix_ms: 7000,
            },
        );
        let release = claim_event("worker-a", "op-a", AdvisoryClaimEventKind::Release);
        let foreign = claim_event("worker-b", "op-a", AdvisoryClaimEventKind::Release);
        let kc = claim_property_key(&claim);
        let kr = claim_property_key(&release);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":kc},{"key":kr}]})),
                    response(200, json!({"value":claim})),
                    response(200, json!({"value":release})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let projection = provider(fake.clone())
            .append_advisory_claim_event("ENG-9", &release, 1000, 0)
            .unwrap();
        assert!(projection.claims.is_empty());
        assert!(
            fake.requests
                .lock_or_recover()
                .iter()
                .all(|request| request.0 == "GET")
        );
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"keys":[{"key":kc}]})),
                    response(200, json!({"value":claim})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake.clone()).append_advisory_claim_event("ENG-9", &foreign, 1000, 0),
            Err(ProviderError::Conflict { .. })
        ));
        assert!(
            fake.requests
                .lock_or_recover()
                .iter()
                .all(|request| request.0 == "GET")
        );
    }

    #[test]
    fn hs2_bpkm76_jira_assigns_current_credential_account() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"accountId":"account-current"})),
                    response(204, json!({})),
                    response(200, issue("ENG-9", "example")),
                    response(200, json!({"comments":[]})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let result = provider(fake.clone()).assign_current_user("ENG-9").unwrap();
        assert_eq!(result.native_id, "ENG-9");
        let requests = fake.requests.lock_or_recover();
        assert!(requests[0].1.ends_with("/myself"));
        assert!(requests[1].1.ends_with("/issue/ENG-9/assignee"));
        assert_eq!(requests[1].3, Some(json!({"accountId":"account-current"})));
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
        let written = text_to_adf(&composed);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"comments":[]})),
                    response(201, json!({"id":"70"})),
                    response(200, issue("ENG-9", "Synthetic question")),
                    response(
                        200,
                        json!({"comments":[
                            {"id":"70","body":written,"created":"2026-08-26T00:02:00Z"},
                            {"id":"71","body":text_to_adf("Use A"),"created":"2026-08-26T00:03:00Z"}
                        ]}),
                    ),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let jira = provider(fake.clone());
        let ticket = jira
            .add_note_with_metadata(
                "ENG-9",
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
        let requests = fake.requests.lock_or_recover();
        assert_eq!(requests[1].0, "POST");
        assert_eq!(requests[1].3.as_ref().unwrap()["body"], written);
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

    /// HS2-5YNASC: the trailer survives Jira's ADF paragraph round trip, and an ordinary
    /// comment ending in the same words is never parsed as a score.
    #[test]
    fn hs2_cv5nmc_explicit_kind_roundtrip_and_kind_edit_refusal() {
        let note_id = hotsheet_model::Ulid::new();
        let score = hotsheet_model::Confidence::new(91).unwrap();
        let written = text_to_adf(&note_trailer::compose_explicit_feedback_comment(
            "not FEEDBACK NEEDED",
            Some(score),
            note_id,
            NoteKind::Regular,
            None,
            true,
        ));
        let mut done = issue("ENG-9", "done");
        done["fields"]["status"]["statusCategory"]["key"] = json!("done");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"comments":[]})),
                    response(201, json!({"id":"70"})),
                    response(200, done),
                    response(
                        200,
                        json!({"comments":[
                            {"id":"70","body":written,"created":"2026-08-26T00:02:00Z"},
                            {"id":"71","body":text_to_adf("Thanks.\n\nConfidence: 50%"),"created":"2026-08-26T00:03:00Z"}
                        ]}),
                    ),
                    // A scored done issue reads its changelog (HS2-N3RMTV); with no status
                    // transition the status catalogue is never requested.
                    response(200, json!({"values":[],"isLast":true})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let jira = provider(fake.clone());
        assert!(jira.supports_note_confidence());
        assert!(!jira.descriptor().capabilities.note_kind_edit);
        // HS2-J4G9GB: linking an existing note is explicitly unsupported, never silent.
        assert!(!jira.descriptor().capabilities.note_response_link);
        assert!(matches!(
            jira.edit_note_with_metadata(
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
            jira.edit_note_with_metadata(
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

        let ticket = jira
            .add_note_with_metadata(
                "ENG-9",
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:02:00Z"),
                    generated_id: note_id,
                },
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: true,
                    human_edited: false,
                    summary: None,
                    confidence: Some(score),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "not FEEDBACK NEEDED".into(),
            )
            .unwrap();
        let requests = fake.requests.lock_or_recover();
        assert_eq!(requests[1].0, "POST");
        assert_eq!(requests[1].3.as_ref().unwrap()["body"], written);
        assert_eq!(ticket.notes[0].text, "not FEEDBACK NEEDED");
        assert_eq!(ticket.notes[0].kind, NoteKind::Regular);
        assert!(ticket.notes[0].kind_explicit);
        assert!(!ticket.notes[0].feedback_request);
        assert_eq!(ticket.notes[0].confidence, Some(91));
        assert_eq!(ticket.notes[1].confidence, None);
        assert_eq!(ticket.latest_confidence, Some(91));
    }

    #[test]
    fn note_confidence_round_trips_through_an_adf_comment_paragraph() {
        let note_id = hotsheet_model::Ulid::new();
        let score = hotsheet_model::Confidence::new(91).unwrap();
        let written = text_to_adf(&note_trailer::compose_comment(
            "## Result\nShipped.",
            Some(score),
            note_id,
        ));
        let mut done = issue("ENG-9", "done");
        done["fields"]["status"]["statusCategory"]["key"] = json!("done");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"comments":[]})),
                    response(201, json!({"id":"70"})),
                    response(200, done),
                    response(
                        200,
                        json!({"comments":[
                            {"id":"70","body":written,"created":"2026-08-26T00:02:00Z"},
                            {"id":"71","body":text_to_adf("Thanks.\n\nConfidence: 50%"),"created":"2026-08-26T00:03:00Z"}
                        ]}),
                    ),
                    // A scored done issue reads its changelog (HS2-N3RMTV); with no status
                    // transition the status catalogue is never requested.
                    response(200, json!({"values":[],"isLast":true})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let jira = provider(fake.clone());
        assert!(jira.supports_note_confidence());
        let ticket = jira
            .add_note_with_metadata(
                "ENG-9",
                MutationContext {
                    now: Timestamp::new("2026-08-26T00:02:00Z"),
                    generated_id: note_id,
                },
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: false,
                    human_edited: false,
                    summary: None,
                    confidence: Some(score),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "## Result\nShipped.".into(),
            )
            .unwrap();
        let requests = fake.requests.lock_or_recover();
        assert_eq!(requests[1].0, "POST");
        assert_eq!(requests[1].3.as_ref().unwrap()["body"], written);
        assert_eq!(ticket.notes[0].text, "## Result\nShipped.");
        assert_eq!(ticket.notes[0].confidence, Some(91));
        assert_eq!(ticket.notes[1].confidence, None);
        assert_eq!(ticket.latest_confidence, Some(91));
    }

    #[test]
    fn maps_adf_identity_and_basic_auth() {
        let fake=Arc::new(Fake{responses:Mutex::new(vec![response(200,issue("ENG-42","broken")),response(200,json!({"comments":[{"id":"7","body":text_to_adf("comment"),"created":"2026-08-26T00:02:00Z"}]}))].into()),..Default::default()});
        let ticket = provider(fake.clone()).get("ENG-42").unwrap();
        assert_eq!(ticket.qualified_id, "jira-eng:ENG-42");
        assert_eq!(ticket.details, "line one\nline two");
        assert_eq!(ticket.status, Status::Started);
        assert_eq!(ticket.priority, Priority::High);
        assert_eq!(ticket.assignees, ["acct-1"]);
        assert_eq!(ticket.notes[0].text, "comment");
        assert!(
            fake.requests.lock_or_recover()[0]
                .2
                .iter()
                .any(|(k, v)| k == "Authorization" && v.starts_with("Basic "))
        );
    }

    #[test]
    fn jira_search_paginates_and_uses_incremental_jql() {
        let fake=Arc::new(Fake{responses:Mutex::new(vec![response(200,json!({"nextPageToken":"page-2","isLast":false,"issues":[issue("ENG-1","one")]})),response(200,json!({"isLast":true,"issues":[issue("ENG-2","two")]}))].into()),..Default::default()});
        let query = TicketQuery {
            updated_after: Some("2026-08-01".into()),
            ..Default::default()
        };
        let tickets = provider(fake.clone()).query(&query).unwrap();
        assert_eq!(tickets.len(), 2);
        let requests = fake.requests.lock_or_recover();
        assert!(
            requests[0].3.as_ref().unwrap()["jql"]
                .as_str()
                .unwrap()
                .contains("updated >=")
        );
        assert_eq!(requests[1].3.as_ref().unwrap()["nextPageToken"], "page-2");
    }

    /// HS2-6QJ59C: JQL receives a date a day before the bound's UTC date (Jira reads it
    /// in the user's zone), and Jira's `+0000` offsets compare by instant locally.
    #[test]
    fn hs2_6qj59c_jira_bound_is_a_widened_date_and_rows_compare_by_instant() {
        let at = |key: &str, updated: &str| {
            let mut row = issue(key, "row");
            row["fields"]["updated"] = json!(updated);
            row
        };
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![response(
                    200,
                    json!({"isLast":true,"issues":[
                        at("ENG-1", "2026-08-01T05:00:00.000+0200"),
                        at("ENG-2", "2026-08-01T03:00:00.000+0200"),
                        at("ENG-3", "2026-07-31T23:30:00.000-0500"),
                    ]}),
                )]
                .into(),
            ),
            ..Default::default()
        });
        let query = TicketQuery {
            updated_after: Some("2026-08-01T10:00:00+08:00".into()),
            ..Default::default()
        };
        let mut ids = provider(fake.clone())
            .query(&query)
            .unwrap()
            .into_iter()
            .map(|row| row.native_id)
            .collect::<Vec<_>>();
        ids.sort();
        // 03:00Z and 04:30Z are after 02:00Z; ENG-2 (01:00Z) is not.
        assert_eq!(ids, ["ENG-1", "ENG-3"]);
        let jql = fake.requests.lock_or_recover()[0].3.as_ref().unwrap()["jql"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(jql.contains("updated >= \"2026-07-31\""), "{jql}");
    }

    /// HS2-5XXM4P: only superset-safe predicates reach JQL, with quoting escaped.
    #[test]
    fn native_filter_pushes_status_closure_and_labels_into_jql() {
        let with = |query: TicketQuery| native_filter(&query, "up-next");
        assert_eq!(with(TicketQuery::default()), "");
        assert_eq!(
            with(TicketQuery {
                status: Some(Status::NotStarted),
                tags: vec!["a\"b".into(), "c\\d".into()],
                text: Some("ignored".into()),
                priority: Some(Priority::High),
                category: Some("Bug".into()),
                ..Default::default()
            }),
            " AND statusCategory not in (3, 4) AND labels = \"a\\\"b\" AND labels = \"c\\\\d\""
        );
        assert_eq!(
            with(TicketQuery {
                status: Some(Status::Completed),
                ..Default::default()
            }),
            " AND statusCategory = 3"
        );
        assert_eq!(
            with(TicketQuery {
                status: Some(Status::Started),
                ..Default::default()
            }),
            " AND statusCategory = 4"
        );
        assert_eq!(
            with(TicketQuery {
                status: Some(Status::Backlog),
                ..Default::default()
            }),
            " AND statusCategory = 3 AND statusCategory != 3"
        );
        assert_eq!(
            with(TicketQuery {
                closed: Some(true),
                ..Default::default()
            }),
            " AND statusCategory = 3"
        );
        assert_eq!(
            with(TicketQuery {
                closed: Some(false),
                ..Default::default()
            }),
            " AND statusCategory != 3"
        );
        assert_eq!(
            with(TicketQuery {
                open_only: true,
                ..Default::default()
            }),
            " AND statusCategory != 3"
        );
        assert_eq!(
            with(TicketQuery {
                open_only: true,
                closed: Some(true),
                ..Default::default()
            }),
            " AND statusCategory = 3 AND statusCategory != 3"
        );

        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"isLast":true,"issues":[issue("ENG-1","one")]})),
                    response(200, json!({"isLast":true,"issues":[issue("ENG-1","one")]})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let query = TicketQuery {
            tags: vec!["customer".into()],
            status: Some(Status::Started),
            ..Default::default()
        };
        assert_eq!(provider(fake.clone()).query(&query).unwrap().len(), 1);
        assert_eq!(
            provider(fake.clone())
                .query_page(&query, None, 50)
                .unwrap()
                .items
                .len(),
            1
        );
        for request in fake.requests.lock_or_recover().iter() {
            assert!(
                request.3.as_ref().unwrap()["jql"]
                    .as_str()
                    .unwrap()
                    .starts_with(
                        "project = ENG AND statusCategory = 4 AND labels = \"customer\" ORDER BY "
                    )
            );
        }
    }

    #[test]
    fn native_page_returns_jira_next_page_token_without_fetching_it() {
        let fake=Arc::new(Fake{responses:Mutex::new(vec![response(200,json!({"nextPageToken":"page-2","isLast":false,"issues":[issue("ENG-1","one")]}))].into()),..Default::default()});
        let page = provider(fake.clone())
            .query_page(&TicketQuery::default(), None, 100)
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.next_cursor.as_deref(), Some("page-2"));
        assert_eq!(fake.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn jira_applies_date_bounds_after_incremental_fetch() {
        let mut later = issue("ENG-2", "two");
        later["fields"]["created"] = json!("2026-08-27T00:00:00Z");
        later["fields"]["updated"] = json!("2026-08-27T00:01:00Z");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![response(
                    200,
                    json!({"isLast":true,"issues":[issue("ENG-1", "one"),later]}),
                )]
                .into(),
            ),
            ..Default::default()
        });
        let tickets = provider(fake)
            .query(&TicketQuery {
                created_before: Some("2026-08-26T23:59:59Z".into()),
                updated_before: Some("2026-08-26T23:59:59Z".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            tickets
                .iter()
                .map(|ticket| ticket.native_id.as_str())
                .collect::<Vec<_>>(),
            ["ENG-1"]
        );
    }

    #[test]
    fn jira_capabilities_reject_workflow_specific_close_and_stale_updates() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![response(200, issue("ENG-9", "remote"))].into()),
            ..Default::default()
        });
        let provider = provider(fake);
        assert!(!provider.descriptor().capabilities.close);
        assert!(matches!(
            provider.close("ENG-9", Timestamp::new("x"), CloseReason::Completed, None),
            Err(ProviderError::Unsupported { .. })
        ));
        assert!(matches!(
            provider.update(
                "ENG-9",
                Timestamp::new("x"),
                ProviderPatch {
                    expected_token: Some("stale".into()),
                    ..Default::default()
                }
            ),
            Err(ProviderError::Conflict { .. })
        ));
    }

    #[test]
    fn blocked_reason_updates_are_explicitly_unsupported() {
        let fake = Arc::new(Fake::default());
        let provider = provider(fake.clone());
        for blocked_reason in [Some(Some("waiting".into())), Some(None)] {
            assert!(matches!(
                provider.update(
                    "ENG-9",
                    Timestamp::new("x"),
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
        assert!(fake.requests.lock_or_recover().is_empty());
    }

    #[test]
    fn hs2_a820c1_milestone_and_due_date_writes_are_refused_before_any_request() {
        let fake = Arc::new(Fake::default());
        let provider = provider(fake.clone());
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
            let result = provider.update("ENG-9", Timestamp::new("2026-11-01T00:00:00Z"), patch);
            assert!(
                matches!(&result, Err(ProviderError::Unsupported { capability: c, .. }) if *c == capability),
                "{capability}"
            );
        }
        assert!(fake.requests.lock_or_recover().is_empty());
    }

    #[test]
    fn hs2_pdshnn_group_writes_are_explicitly_unsupported() {
        let fake = Arc::new(Fake::default());
        let provider = provider(fake.clone());
        assert!(!provider.descriptor().capabilities.groups);
        assert!(provider.group_directory().is_err());
        for group in [Some(Some("Sprint".into())), Some(None)] {
            assert!(matches!(
                provider.update(
                    "ENG-9",
                    Timestamp::new("x"),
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
        assert!(fake.requests.lock_or_recover().is_empty());
    }

    #[test]
    fn jira_rate_limit_is_typed() {
        let mut limited = response(429, json!({"errorMessages":["slow down"]}));
        limited.headers.insert("retry-after".into(), "30".into());
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![limited].into()),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake).get("ENG-1"),
            Err(ProviderError::RateLimited {
                retry_after_seconds: Some(30),
                ..
            })
        ));
    }

    #[test]
    #[ignore = "reads a real Jira project; set HOTSHEET_JIRA_LIVE_BASE_URL/PROJECT/EMAIL/TOKEN"]
    fn jira_live_contract_drift() {
        let connection = ProviderConnection {
            id: "jira-live".into(),
            provider: "jira".into(),
            locator: std::env::var("HOTSHEET_JIRA_LIVE_PROJECT").expect("live project"),
            name: None,
            default: false,
            settings: json!({
                "base_url":std::env::var("HOTSHEET_JIRA_LIVE_BASE_URL").expect("base url"),
                "email":std::env::var("HOTSHEET_JIRA_LIVE_EMAIL").expect("email")
            }),
            disabled: false,
        };
        let provider = JiraProvider::live(
            JiraConfig::from_connection(
                &connection,
                crate::live_credentials::live_token("HOTSHEET_JIRA_LIVE_TOKEN"),
            )
            .unwrap(),
        );
        provider
            .query(&TicketQuery {
                limit: Some(1),
                ..Default::default()
            })
            .unwrap();
    }

    /// HS2-5XXM4P: live search page count and latency for a full project read versus a
    /// pushed-down label read. Seed with labeled `[HS2 benchmark]` issues in a throwaway
    /// project; set `HOTSHEET_JIRA_LIVE_PROFILE_LABEL` to the sparse label.
    #[test]
    #[ignore = "reads a real Jira project; set HOTSHEET_JIRA_LIVE_* and HOTSHEET_JIRA_LIVE_PROFILE_LABEL"]
    fn jira_live_pushdown_profile() {
        struct Counting(UreqGitHubTransport, std::sync::atomic::AtomicUsize);
        impl HttpTransport for Counting {
            fn request(
                &self,
                method: &str,
                url: &str,
                headers: &[(&str, String)],
                body: Option<&Value>,
            ) -> Result<HttpResponse, String> {
                self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.0.request(method, url, headers, body)
            }
        }
        let env = |name: &str| std::env::var(name).expect(name);
        let transport = Arc::new(Counting(
            UreqGitHubTransport,
            std::sync::atomic::AtomicUsize::new(0),
        ));
        let provider = JiraProvider::new(
            JiraConfig {
                connection_id: "jira-live".into(),
                project_key: env("HOTSHEET_JIRA_LIVE_PROJECT"),
                base_url: env("HOTSHEET_JIRA_LIVE_BASE_URL"),
                email: env("HOTSHEET_JIRA_LIVE_EMAIL"),
                api_root: None,
                token: crate::live_credentials::live_token("HOTSHEET_JIRA_LIVE_TOKEN").into(),
                default: false,
                up_next_label: "up-next".into(),
                group_labels: false,
            },
            transport.clone(),
        );
        let label = env("HOTSHEET_JIRA_LIVE_PROFILE_LABEL");
        for (name, query) in [
            ("full", TicketQuery::default()),
            (
                "label",
                TicketQuery {
                    tags: vec![label.clone()],
                    ..Default::default()
                },
            ),
            (
                "label+open",
                TicketQuery {
                    tags: vec![label.clone()],
                    open_only: true,
                    ..Default::default()
                },
            ),
        ] {
            transport.1.store(0, std::sync::atomic::Ordering::Relaxed);
            let started = Instant::now();
            let rows = provider.query(&query).unwrap();
            println!(
                "jira-live-pushdown mode={name} rows={} requests={} elapsed_ms={}",
                rows.len(),
                transport.1.load(std::sync::atomic::Ordering::Relaxed),
                started.elapsed().as_millis()
            );
        }
    }

    /// HS2-7D9BPK: the reopen-history bound against a real Jira changelog and status
    /// catalogue. The Jira adapter cannot transition status, so the operator prepares an
    /// issue by hand: a Hot Sheet scored comment, Done, reopened, Done again (optionally a
    /// later scored comment). `HOTSHEET_JIRA_LIVE_REOPENED_EXPECTED` is the score the issue
    /// should report now, or `none`.
    #[test]
    #[ignore = "reads a prepared real Jira issue; set HOTSHEET_JIRA_LIVE_BASE_URL/PROJECT/EMAIL/TOKEN, HOTSHEET_JIRA_LIVE_REOPENED_ISSUE and HOTSHEET_JIRA_LIVE_REOPENED_EXPECTED"]
    fn jira_live_reopen_bounds_latest_confidence() {
        let connection = ProviderConnection {
            id: "jira-live".into(),
            provider: "jira".into(),
            locator: std::env::var("HOTSHEET_JIRA_LIVE_PROJECT").expect("live project"),
            name: None,
            default: false,
            settings: json!({
                "base_url":std::env::var("HOTSHEET_JIRA_LIVE_BASE_URL").expect("base url"),
                "email":std::env::var("HOTSHEET_JIRA_LIVE_EMAIL").expect("email")
            }),
            disabled: false,
        };
        let provider = JiraProvider::live(
            JiraConfig::from_connection(
                &connection,
                crate::live_credentials::live_token("HOTSHEET_JIRA_LIVE_TOKEN"),
            )
            .unwrap(),
        );
        let issue = std::env::var("HOTSHEET_JIRA_LIVE_REOPENED_ISSUE").expect("prepared issue key");
        let expected =
            std::env::var("HOTSHEET_JIRA_LIVE_REOPENED_EXPECTED").expect("expected score");
        let expected = (expected != "none").then(|| expected.parse::<u8>().expect("0-100 or none"));
        let ticket = provider.get(&issue).unwrap();
        assert_eq!(
            ticket.status,
            Status::Completed,
            "prepare the issue in a done status"
        );
        assert!(
            ticket.notes.iter().any(|note| note.confidence.is_some()),
            "prepare the issue with a Hot Sheet scored comment"
        );
        assert_eq!(ticket.latest_confidence, expected);
    }

    /// The Hot Sheet scored comment payload the prep helper posts: exactly what
    /// `add_note_with_metadata` writes, so the live read parses the same trailer.
    fn scored_note_payload(text: &str, score: u8, note_id: hotsheet_model::Ulid) -> Value {
        let confidence = hotsheet_model::Confidence::new(u64::from(score)).expect("0-100 score");
        json!({ "body": text_to_adf(&note_trailer::compose_comment(text, Some(confidence), note_id)) })
    }

    /// The transition the prep helper takes next from a `GET issue/{key}/transitions`
    /// response, and whether it lands in the wanted category. Toward done it takes a direct
    /// done-category transition, or else steps through an in-progress one (workflows that
    /// forbid To Do -> Done). Toward reopen it takes any not-done target, preferring
    /// in-progress over to-do.
    fn next_transition(transitions: &Value, want_done: bool) -> Option<(String, bool)> {
        let candidates = transitions
            .get("transitions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|transition| {
                let id = transition.get("id").and_then(Value::as_str)?;
                let category = transition
                    .pointer("/to/statusCategory/key")
                    .and_then(Value::as_str)?;
                Some((id.to_owned(), category.to_owned()))
            })
            .collect::<Vec<_>>();
        let find = |category: &str| {
            candidates
                .iter()
                .find(|(_, candidate)| candidate == category)
                .map(|(id, _)| id.clone())
        };
        if want_done {
            find("done")
                .map(|id| (id, true))
                .or_else(|| find("indeterminate").map(|id| (id, false)))
        } else {
            find("indeterminate")
                .or_else(|| find("new"))
                .map(|id| (id, true))
        }
    }

    /// The live prep helper only writes with an explicit opt-in.
    fn require_write_opt_in(write: Option<&str>) -> Result<(), String> {
        (write == Some("1"))
            .then_some(())
            .ok_or_else(|| "set HOTSHEET_JIRA_LIVE_WRITE=1 to create the reopened issue".into())
    }

    /// The live prep helper only touches issues of the configured project.
    fn require_project_issue(project: &str, key: &str) -> Result<(), String> {
        match key
            .strip_prefix(project)
            .and_then(|rest| rest.strip_prefix('-'))
        {
            Some(number) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
                Ok(())
            }
            _ => Err(format!(
                "{key} is not an issue of HOTSHEET_JIRA_LIVE_PROJECT={project}; refusing to write"
            )),
        }
    }

    /// The score the prepared issue should report: the pre-reopen score never survives the
    /// reopen (`note_trailer::latest_confidence` keeps only notes strictly after the last
    /// reopen), so only a scored comment written after the final re-completion counts.
    fn expected_reopened_confidence(later_score: Option<u8>) -> Option<u8> {
        later_score
    }

    fn status_category(provider: &JiraProvider, key: &str) -> String {
        let response = provider
            .request(
                "GET",
                &provider.endpoint(&format!("issue/{key}?fields=status")),
                None,
            )
            .unwrap();
        provider
            .json::<Value>(response)
            .unwrap()
            .pointer("/fields/status/statusCategory/key")
            .and_then(Value::as_str)
            .expect("issue status category")
            .to_owned()
    }

    /// Transition `key` until it is (or is no longer) in the done category, discovering
    /// transition ids from the issue's own workflow. Returns the transition ids taken.
    fn drive_status(provider: &JiraProvider, key: &str, want_done: bool) -> Vec<String> {
        let mut taken = Vec::new();
        for _ in 0..4 {
            if (status_category(provider, key) == "done") == want_done {
                return taken;
            }
            let url = provider.endpoint(&format!("issue/{key}/transitions"));
            let transitions = provider
                .json::<Value>(provider.request("GET", &url, None).unwrap())
                .unwrap();
            let (id, _) = next_transition(&transitions, want_done).unwrap_or_else(|| {
                panic!("{key} has no transition toward done={want_done}: {transitions}")
            });
            provider
                .request("POST", &url, Some(&json!({"transition":{"id":id}})))
                .unwrap();
            taken.push(id);
        }
        panic!("{key} did not reach done={want_done} within 4 transitions");
    }

    /// HS2-JNM42S: one-time preparation of the issue `jira_live_reopen_bounds_latest_confidence`
    /// reads. Creates an `[HS2 benchmark]` issue in `HOTSHEET_JIRA_LIVE_PROJECT`, posts a
    /// scored comment, moves it Done -> reopened -> Done (optionally a later scored comment
    /// from `HOTSHEET_JIRA_LIVE_REOPENED_LATER_SCORE`), and prints the `.env` lines.
    #[test]
    #[ignore = "writes a real Jira issue; set HOTSHEET_JIRA_LIVE_BASE_URL/PROJECT/EMAIL/TOKEN and HOTSHEET_JIRA_LIVE_WRITE=1"]
    fn jira_live_prepare_reopened_issue() {
        require_write_opt_in(std::env::var("HOTSHEET_JIRA_LIVE_WRITE").ok().as_deref()).unwrap();
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name}"));
        let project = env("HOTSHEET_JIRA_LIVE_PROJECT");
        let later_score = std::env::var("HOTSHEET_JIRA_LIVE_REOPENED_LATER_SCORE")
            .ok()
            .map(|value| value.parse::<u8>().expect("later score 0-100"));
        let provider = JiraProvider::live(JiraConfig {
            connection_id: "jira-live".into(),
            project_key: project.clone(),
            base_url: env("HOTSHEET_JIRA_LIVE_BASE_URL"),
            email: env("HOTSHEET_JIRA_LIVE_EMAIL"),
            api_root: None,
            token: crate::live_credentials::live_token("HOTSHEET_JIRA_LIVE_TOKEN").into(),
            default: false,
            up_next_label: "up-next".into(),
            group_labels: false,
        });
        let found = provider
            .json::<Value>(
                provider
                    .request(
                        "GET",
                        &provider.endpoint(&format!("project/{project}")),
                        None,
                    )
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(
            found.get("key").and_then(Value::as_str),
            Some(project.as_str()),
            "the live site's project must be HOTSHEET_JIRA_LIVE_PROJECT"
        );
        let issue_type = std::env::var("HOTSHEET_JIRA_LIVE_ISSUE_TYPE").unwrap_or("Task".into());
        let created: JiraCreated = provider
            .json(
                provider
                    .request(
                        "POST",
                        &provider.endpoint("issue"),
                        Some(&json!({"fields":{
                            "project":{"key":project},
                            "summary":"[HS2 benchmark] reopened-history",
                            "description":text_to_adf("Prepared by jira_live_prepare_reopened_issue (HS2-JNM42S) for jira_live_reopen_bounds_latest_confidence."),
                            "issuetype":{"name":issue_type},
                            "labels":["hs2-benchmark"]
                        }})),
                    )
                    .unwrap(),
            )
            .unwrap();
        let key = created.key;
        require_project_issue(&project, &key).unwrap();
        let comment_url = provider.endpoint(&format!("issue/{key}/comment"));
        // Distinct second-level timestamps keep comment < done < reopen < done < comment.
        let pause = || std::thread::sleep(std::time::Duration::from_millis(1500));
        provider
            .request(
                "POST",
                &comment_url,
                Some(&scored_note_payload(
                    "Shipped before the reopen.",
                    80,
                    hotsheet_model::Ulid::new(),
                )),
            )
            .unwrap();
        pause();
        let done = drive_status(&provider, &key, true);
        pause();
        let reopened = drive_status(&provider, &key, false);
        pause();
        let redone = drive_status(&provider, &key, true);
        if let Some(score) = later_score {
            pause();
            provider
                .request(
                    "POST",
                    &comment_url,
                    Some(&scored_note_payload(
                        "Shipped again after the reopen.",
                        score,
                        hotsheet_model::Ulid::new(),
                    )),
                )
                .unwrap();
        }
        println!(
            "jira-live-prep {key}: transitions done={done:?} reopen={reopened:?} done={redone:?}"
        );
        println!("HOTSHEET_JIRA_LIVE_REOPENED_ISSUE={key}");
        println!(
            "HOTSHEET_JIRA_LIVE_REOPENED_EXPECTED={}",
            expected_reopened_confidence(later_score)
                .map_or_else(|| "none".to_owned(), |score| score.to_string())
        );
    }

    #[test]
    fn prep_scored_comment_parses_back_as_a_hot_sheet_score() {
        let note_id = hotsheet_model::Ulid::new();
        let payload = scored_note_payload("Shipped before the reopen.", 80, note_id);
        let body = adf_to_text(payload.get("body"));
        assert!(body.contains(&note_trailer::note_marker(note_id)));
        assert_eq!(
            note_trailer::parse_comment(&body),
            ("Shipped before the reopen.".to_owned(), Some(80))
        );
    }

    #[test]
    fn prep_transition_selection_follows_status_categories() {
        let transitions = |targets: &[(&str, &str)]| {
            json!({"transitions": targets.iter().map(|(id, category)| json!({
                "id": id, "name": id, "to": {"statusCategory": {"key": category}}
            })).collect::<Vec<_>>()})
        };
        let all = transitions(&[("11", "new"), ("21", "indeterminate"), ("31", "done")]);
        assert_eq!(next_transition(&all, true), Some(("31".into(), true)));
        assert_eq!(next_transition(&all, false), Some(("21".into(), true)));
        let no_done = transitions(&[("11", "new"), ("21", "indeterminate")]);
        assert_eq!(next_transition(&no_done, true), Some(("21".into(), false)));
        let to_do_only = transitions(&[("11", "new"), ("31", "done")]);
        assert_eq!(
            next_transition(&to_do_only, false),
            Some(("11".into(), true))
        );
        let done_only = transitions(&[("31", "done")]);
        assert_eq!(next_transition(&done_only, false), None);
        assert_eq!(next_transition(&transitions(&[("11", "new")]), true), None);
        assert_eq!(next_transition(&json!({}), true), None);
        assert_eq!(
            next_transition(&json!({"transitions":[{"id":"9"}]}), true),
            None,
            "a transition without a target category is never taken"
        );
    }

    /// The driver steps To Do -> In Progress -> Done when a workflow has no direct edge,
    /// then reopens with one transition, posting each discovered id.
    #[test]
    fn prep_drives_status_through_discovered_transitions() {
        let status = |category: &str| {
            response(
                200,
                json!({"fields":{"status":{"statusCategory":{"key":category}}}}),
            )
        };
        let edges = |targets: &[(&str, &str)]| {
            response(
                200,
                json!({"transitions": targets.iter().map(|(id, category)| json!({
                    "id": id, "to": {"statusCategory": {"key": category}}
                })).collect::<Vec<_>>()}),
            )
        };
        let no_content = || HttpResponse {
            status: 204,
            headers: HashMap::new(),
            body: String::new(),
        };
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    status("new"),
                    edges(&[("21", "indeterminate")]),
                    no_content(),
                    status("indeterminate"),
                    edges(&[("11", "new"), ("31", "done")]),
                    no_content(),
                    status("done"),
                    status("done"),
                    edges(&[("21", "indeterminate"), ("11", "new")]),
                    no_content(),
                    status("indeterminate"),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let jira = provider(fake.clone());
        assert_eq!(drive_status(&jira, "ENG-7", true), ["21", "31"]);
        assert_eq!(drive_status(&jira, "ENG-7", false), ["21"]);
        let requests = fake.requests.lock_or_recover();
        assert!(requests[0].1.ends_with("/issue/ENG-7?fields=status"));
        assert_eq!(requests[1].0, "GET");
        assert!(requests[1].1.ends_with("/issue/ENG-7/transitions"));
        assert_eq!(requests[2].0, "POST");
        assert_eq!(requests[2].3, Some(json!({"transition":{"id":"21"}})));
        assert_eq!(requests[5].3, Some(json!({"transition":{"id":"31"}})));
        assert_eq!(requests[9].3, Some(json!({"transition":{"id":"21"}})));
        assert_eq!(requests.len(), 11);
    }

    #[test]
    fn prep_guards_require_opt_in_and_the_configured_project() {
        assert!(require_write_opt_in(Some("1")).is_ok());
        assert!(require_write_opt_in(Some("true")).is_err());
        assert!(require_write_opt_in(None).is_err());
        assert!(require_project_issue("HS2T", "HS2T-42").is_ok());
        for key in [
            "ENG-42", "HS2TX-42", "HS2T-", "HS2T-4a", "HS2T42", "hs2t-42",
        ] {
            assert!(require_project_issue("HS2T", key).is_err(), "{key}");
        }
    }

    /// The printed expectation matches the provider's own bound on the prepared timeline:
    /// score 80, Done, reopened, Done, then an optional later score.
    #[test]
    fn prep_expected_score_matches_the_reopen_bound() {
        let note = |created: &str, score: u8| ApiNote {
            id: created.into(),
            hotsheet_note_id: None,
            kind: NoteKind::Regular,
            created_at: created.into(),
            edited_at: created.into(),
            summary: None,
            confidence: Some(score),
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: hotsheet_model::AiFeedback::from_legacy_text("Shipped."),
            human_edited: false,
            actor: None,
            text: "Shipped.".into(),
        };
        let reopen = Some("2026-08-26T00:00:03.000+0000");
        let before = note("2026-08-26T00:00:00.000+0000", 80);
        for later in [None, Some(66)] {
            let mut notes = vec![before.clone()];
            if let Some(score) = later {
                notes.push(note("2026-08-26T00:00:06.000+0000", score));
            }
            assert_eq!(
                note_trailer::latest_confidence(Status::Completed, &notes, reopen),
                expected_reopened_confidence(later)
            );
        }
    }

    fn scored_comment(id: &str, score: u64, created: &str) -> Value {
        let body = text_to_adf(&note_trailer::compose_comment(
            "Shipped.",
            Some(hotsheet_model::Confidence::new(score).unwrap()),
            hotsheet_model::Ulid::new(),
        ));
        json!({"id": id, "body": body, "created": created})
    }

    fn status_change(created: &str, from: &str, to: &str) -> Value {
        json!({"created": created, "items": [
            {"field": "assignee", "from": null, "to": "acct-1"},
            {"field": "status", "from": from, "to": to}
        ]})
    }

    /// HS2-N3RMTV: the changelog's transitions out of the `done` category bound the score.
    /// Two done statuses ("Done" 3, "Won't Do" 4) and paging by `startAt` are exercised; a
    /// move between done statuses is not a reopen.
    #[test]
    fn latest_confidence_is_bounded_by_the_latest_changelog_reopen() {
        let mut done = issue("ENG-9", "done");
        done["fields"]["status"]["statusCategory"]["key"] = json!("done");
        let changelog = || {
            vec![
                response(
                    200,
                    json!({"values":[
                        status_change("2026-08-26T08:30:00.000+0800", "1", "3")
                    ],"isLast":false}),
                ),
                response(
                    200,
                    json!({"values":[
                        // Reopened Done -> In Progress at 01:00Z (09:00 +0800).
                        status_change("2026-08-26T09:00:00.000+0800", "3", "2"),
                        status_change("2026-08-26T02:00:00.000+0000", "2", "3"),
                        // Done -> Won't Do stays done: not a reopen.
                        status_change("2026-08-26T03:00:00.000+0000", "3", "4")
                    ],"isLast":true}),
                ),
                response(
                    200,
                    json!([
                        {"id":"1","statusCategory":{"key":"new"}},
                        {"id":"2","statusCategory":{"key":"indeterminate"}},
                        {"id":"3","statusCategory":{"key":"done"}},
                        {"id":"4","statusCategory":{"key":"done"}}
                    ]),
                ),
            ]
        };
        let old = scored_comment("70", 80, "2026-08-26T00:45:00.000+0000");
        let mut responses = vec![
            response(200, done.clone()),
            response(200, json!({"comments":[old.clone()]})),
        ];
        responses.extend(changelog());
        responses.push(response(200, done));
        responses.push(response(
            200,
            json!({"comments":[old, scored_comment("71", 66, "2026-08-26T09:30:00.000+0800")]}),
        ));
        responses.extend(changelog());
        let fake = Arc::new(Fake {
            responses: Mutex::new(responses.into()),
            ..Default::default()
        });
        let jira = provider(fake.clone());
        assert_eq!(
            jira.get("ENG-9").unwrap().latest_confidence,
            None,
            "the pre-reopen score does not survive the re-completion"
        );
        assert_eq!(jira.get("ENG-9").unwrap().latest_confidence, Some(66));
        let requests = fake.requests.lock_or_recover();
        assert!(
            requests[2]
                .1
                .ends_with("/issue/ENG-9/changelog?startAt=0&maxResults=100")
        );
        assert!(
            requests[3]
                .1
                .ends_with("/issue/ENG-9/changelog?startAt=1&maxResults=100")
        );
        assert!(requests[4].1.ends_with("/rest/api/3/status"));
        assert_eq!(requests.len(), 10);
    }

    fn plain_comments(from: u64, count: u64) -> Vec<Value> {
        (from..from + count)
            .map(|id| json!({"id": id.to_string(), "body": text_to_adf(&format!("note {id}")), "created": "2026-08-26T00:00:00.000+0000"}))
            .collect()
    }

    /// HS2-9GS5TS: comments past the first 100 are read by paging `startAt` up to `total`, so
    /// the newest scored comment still sets `latest_confidence`.
    #[test]
    fn detail_read_pages_comments_by_start_at_up_to_total() {
        let mut done = issue("ENG-9", "done");
        done["fields"]["status"]["statusCategory"]["key"] = json!("done");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, done),
                    response(
                        200,
                        json!({"startAt":0,"maxResults":100,"total":101,"comments":plain_comments(1, 100)}),
                    ),
                    response(
                        200,
                        json!({"startAt":100,"maxResults":100,"total":101,"comments":[
                            scored_comment("101", 88, "2026-08-26T05:00:00.000+0000")
                        ]}),
                    ),
                    response(200, json!({"values":[],"isLast":true})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let ticket = provider(fake.clone()).get("ENG-9").unwrap();
        assert_eq!(ticket.notes.len(), 101);
        assert_eq!(ticket.latest_confidence, Some(88));
        let requests = fake.requests.lock_or_recover();
        assert!(
            requests[1]
                .1
                .ends_with("/issue/ENG-9/comment?startAt=0&maxResults=100")
        );
        assert!(
            requests[2]
                .1
                .ends_with("/issue/ENG-9/comment?startAt=100&maxResults=100")
        );
        assert_eq!(requests.len(), 4);
    }

    /// Page boundaries: `total` exactly 100 needs no second request; without `total`, a full
    /// page asks once more and an empty page ends the list.
    #[test]
    fn comment_paging_stops_at_total_or_an_empty_page() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, issue("ENG-9", "exact")),
                    response(200, json!({"total":100,"comments":plain_comments(1, 100)})),
                    response(200, issue("ENG-9", "no total")),
                    response(200, json!({"comments":plain_comments(1, 100)})),
                    response(200, json!({"comments":[]})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let jira = provider(fake.clone());
        assert_eq!(jira.get("ENG-9").unwrap().notes.len(), 100);
        assert_eq!(jira.get("ENG-9").unwrap().notes.len(), 100);
        let requests = fake.requests.lock_or_recover();
        assert!(
            requests[4]
                .1
                .ends_with("/issue/ENG-9/comment?startAt=100&maxResults=100")
        );
        assert_eq!(requests.len(), 5);
    }

    /// The `add_note` retry finds its idempotency marker on the second page and posts nothing.
    #[test]
    fn add_note_retry_finds_its_marker_past_the_first_comment_page() {
        let note_id = hotsheet_model::Ulid::new();
        let marker = json!({
            "id": "101",
            "body": text_to_adf(&format!("Done.\n\n{}", note_trailer::note_marker(note_id))),
            "created": "2026-08-26T05:00:00.000+0000"
        });
        let first = || response(200, json!({"total":101,"comments":plain_comments(1, 100)}));
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    first(),
                    response(200, json!({"total":101,"comments":[marker.clone()]})),
                    response(200, issue("ENG-9", "retried")),
                    first(),
                    response(200, json!({"total":101,"comments":[marker]})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let ticket = provider(fake.clone())
            .add_note(
                "ENG-9",
                MutationContext {
                    now: Timestamp::new("2026-08-27T00:00:00Z"),
                    generated_id: note_id,
                },
                NoteKind::Regular,
                "Done.".into(),
            )
            .unwrap();
        assert_eq!(ticket.notes.len(), 101);
        let requests = fake.requests.lock_or_recover();
        assert!(
            requests.iter().all(|request| request.0 == "GET"),
            "no duplicate POST"
        );
        assert_eq!(requests.len(), 5);
    }
    #[test]
    fn unscored_or_open_issues_skip_the_changelog_request() {
        let mut done = issue("ENG-9", "done");
        done["fields"]["status"]["statusCategory"]["key"] = json!("done");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, issue("ENG-9", "open")),
                    response(
                        200,
                        json!({"comments":[scored_comment("70", 80, "2026-08-26T00:45:00.000+0000")]}),
                    ),
                    response(200, done),
                    response(200, json!({"comments":[]})),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let jira = provider(fake.clone());
        assert_eq!(jira.get("ENG-9").unwrap().latest_confidence, None);
        assert_eq!(jira.get("ENG-9").unwrap().latest_confidence, None);
        assert_eq!(fake.requests.lock_or_recover().len(), 4);
    }
}
