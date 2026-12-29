use hotsheet_sync::secret::SecretString;
use std::sync::Arc;
use std::time::Instant;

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
use serde::Deserialize;
use serde_json::{Value, json};

use crate::common::{
    self, MAX_HISTORY_PAGES, NATIVE_KEYSET_PAGE, parse_json, strip_transfer_markers,
    transfer_marker, transfer_suffix,
};
use crate::http_failure::{self, ProviderHttpPolicy};
use crate::note_trailer;

mod attachments;

/// Trash labels, restore, and permission-checked permanent deletion (HS2-DBKM89).
#[path = "gitlab_trash.rs"]
mod trash;

/// The `hs-group:<id>` label mapping (HS2-PQ4A2C).
#[cfg(test)]
#[path = "gitlab_groups_tests.rs"]
mod groups_tests;

use crate::github::{GitHubTransport as HttpTransport, HttpResponse, UreqGitHubTransport};

#[derive(Debug, Clone)]
pub struct GitLabConfig {
    pub connection_id: String,
    pub project: String,
    pub api_base: String,
    pub token: SecretString,
    /// The token is a GitLab OAuth access token sent as `Authorization: Bearer` (HS2-TQJBTF);
    /// otherwise a pasted personal, project or group access token sent as `PRIVATE-TOKEN`.
    pub oauth: bool,
    pub default: bool,
    /// Groups through `hs-group:<id>` labels (HS2-PQ4A2C); off by default.
    pub group_labels: bool,
}

impl GitLabConfig {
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
            provider: "gitlab".into(),
            display_name: format!("GitLab {}", self.project),
            locator: self.project.clone(),
            default: self.default,
            capabilities: capabilities(self.group_labels),
        }
    }

    pub fn from_connection(
        connection: &ProviderConnection,
        token: impl Into<String>,
    ) -> Result<Self, ProviderError> {
        if !connection.is_provider(ProviderKind::GitLab) || !connection.locator.contains('/') {
            return Err(ProviderError::Conflict {
                ticket: connection.id.clone(),
                message: "GitLab locator must be a namespace/project path".into(),
            });
        }
        Ok(Self {
            connection_id: connection.id.clone(),
            project: connection.locator.clone(),
            api_base: connection
                .settings
                .get("api_base")
                .and_then(Value::as_str)
                .unwrap_or("https://gitlab.com/api/v4")
                .into(),
            token: SecretString::new(token),
            oauth: crate::gitlab_oauth::uses_oauth(&connection.settings),
            default: connection.default,
            group_labels: crate::group_label::enabled(&connection.id, &connection.settings)?,
        })
    }

    /// The authentication header for this source's token (HS2-TQJBTF).
    pub(crate) fn auth_header(&self) -> (&'static str, String) {
        if self.oauth {
            ("Authorization", format!("Bearer {}", self.token.expose()))
        } else {
            ("PRIVATE-TOKEN", self.token.expose().to_owned())
        }
    }
}

#[derive(Clone)]
pub struct GitLabProvider {
    config: GitLabConfig,
    transport: Arc<dyn HttpTransport>,
}

impl GitLabProvider {
    pub fn new(config: GitLabConfig, transport: Arc<dyn HttpTransport>) -> Self {
        Self { config, transport }
    }

    pub fn live(config: GitLabConfig) -> Self {
        Self::new(config, Arc::new(UreqGitHubTransport))
    }

    fn endpoint(&self, suffix: &str) -> String {
        format!(
            "{}/projects/{}/{}",
            self.config.api_base.trim_end_matches('/'),
            encode_path(&self.config.project),
            suffix.trim_start_matches('/')
        )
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
            self.config.auth_header(),
            ("User-Agent", "hotsheet2".into()),
        ];
        self.transport
            .request(method, url, &headers, body)
            .map_err(|message| http_failure::unavailable(&self.config.connection_id, message))
    }

    /// Map a GitLab status to a typed provider error (shared by JSON and binary requests).
    fn checked(&self, url: &str, response: HttpResponse) -> Result<HttpResponse, ProviderError> {
        http_failure::classify_status(
            ProviderHttpPolicy::GitLab,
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
            ProviderHttpPolicy::GitLab,
            &self.config.connection_id,
            &response.body,
        )
    }

    fn issue(&self, native_id: &str) -> Result<GitLabIssue, ProviderError> {
        validate_iid(native_id)?;
        let response = self.request("GET", &self.endpoint(&format!("issues/{native_id}")), None)?;
        self.json(response)
    }

    /// Every `reopened` resource state event (HS2-N3RMTV), following `x-next-page`.
    fn reopen_times(&self, native_id: &str) -> Result<Vec<String>, ProviderError> {
        let mut reopens = Vec::new();
        let mut page = String::from("1");
        for _ in 0..MAX_HISTORY_PAGES {
            let response = self.request(
                "GET",
                &self.endpoint(&format!(
                    "issues/{native_id}/resource_state_events?per_page=100&page={page}"
                )),
                None,
            )?;
            let next = response
                .headers
                .get("x-next-page")
                .filter(|value| !value.is_empty())
                .cloned();
            let events: Vec<GitLabStateEvent> = self.json(response)?;
            reopens.extend(
                events
                    .into_iter()
                    .filter(|event| event.state == "reopened")
                    .map(|event| event.created_at),
            );
            match next {
                Some(next) => page = next,
                None => break,
            }
        }
        Ok(reopens)
    }

    /// Every issue note (HS2-9GS5TS), following `x-next-page` so notes past the first 100 —
    /// the newest scored note or an `add_note` idempotency marker — are never dropped.
    fn notes(&self, native_id: &str) -> Result<Vec<GitLabNote>, ProviderError> {
        let mut notes = Vec::new();
        let mut page = String::from("1");
        for _ in 0..MAX_HISTORY_PAGES {
            let response = self.request(
                "GET",
                &self.endpoint(&format!(
                    "issues/{native_id}/notes?per_page=100&page={page}"
                )),
                None,
            )?;
            let next = response
                .headers
                .get("x-next-page")
                .filter(|value| !value.is_empty())
                .cloned();
            notes.extend(self.json::<Vec<GitLabNote>>(response)?);
            match next {
                Some(next) => page = next,
                None => break,
            }
        }
        Ok(notes)
    }

    /// Reject filters the native page API cannot evaluate (shared by paged reads).
    fn check_query_filters(&self, query: &TicketQuery) -> Result<(), ProviderError> {
        if query.review_requested.is_some()
            || query.review_by.is_some()
            || query.claimed.is_some()
            || query.blocked.is_some()
            || query.page_after.is_some()
            || query.up_next_only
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
        updated_after: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<GitLabIssue>, Option<String>), ProviderError> {
        let page = cursor
            .unwrap_or("1")
            .parse::<u32>()
            .map_err(|_| ProviderError::Conflict {
                ticket: self.config.connection_id.clone(),
                message: "invalid GitLab page cursor".into(),
            })?;
        let mut url = self.endpoint(&format!(
            "issues?scope=all&order_by=created_at&sort=asc&per_page={}&page={page}",
            limit.min(100)
        ));
        // HS2-6QJ59C: as GitHub's `since`, a UTC superset bound or none.
        if let Some(after) = updated_after.and_then(crate::native_time::utc_lower_bound) {
            url.push_str("&updated_after=");
            url.push_str(&after);
        }
        let response = self.request("GET", &url, None)?;
        let next = response
            .headers
            .get("x-next-page")
            .filter(|value| !value.is_empty())
            .cloned();
        Ok((self.json::<Vec<GitLabIssue>>(response)?, next))
    }

    fn list_issues(&self, updated_after: Option<&str>) -> Result<Vec<GitLabIssue>, ProviderError> {
        let mut cursor = None;
        let mut issues = Vec::new();
        loop {
            let (page, next) = self.issue_page(cursor.as_deref(), updated_after, 100)?;
            issues.extend(page);
            let Some(next) = next else { break };
            cursor = Some(next);
        }
        Ok(issues)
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

    fn ticket(&self, issue: GitLabIssue, notes: Vec<GitLabNote>) -> ApiTicket {
        let category = mapped_label(&issue.labels, "category:").unwrap_or_else(|| "issue".into());
        let priority = mapped_label(&issue.labels, "priority:")
            .as_deref()
            .and_then(parse_priority)
            .unwrap_or_default();
        let deleted_from = trash::deleted_from(&issue.labels);
        let status = if issue.state == "closed" {
            if issue.labels.iter().any(|label| label == trash::TRASH_LABEL) {
                // A closed issue carrying the Trash label is in Trash, never Completed.
                Status::Deleted
            } else {
                Status::Completed
            }
        } else if issue.labels.iter().any(|label| label == "status:started") {
            Status::Started
        } else if issue.labels.iter().any(|label| label == "status:backlog") {
            Status::Backlog
        } else {
            Status::NotStarted
        };
        let body = issue.description.unwrap_or_default();
        let native_id = issue.iid.to_string();
        // Upload notes this provider wrote project as attachments, not notes (HS2-ENHE8K).
        let mut attachments = Vec::new();
        let notes = notes
            .into_iter()
            .filter(|note| !note.system)
            .filter(|note| match attachments::project(note) {
                Some(attachment) => {
                    attachments.push(attachment);
                    false
                }
                None => true,
            })
            .map(|note| {
                let (text, confidence) = note_trailer::parse_comment(&note.body);
                let (feedback_request, response_to) =
                    note_trailer::parse_feedback_metadata(&note.body);
                ApiNote {
                    id: note.id.to_string(),
                    hotsheet_note_id: note_trailer::parse_note_id(&note.body),
                    kind: note_trailer::parse_explicit_kind(&note.body).unwrap_or_else(|| {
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
                    kind_explicit: note_trailer::parse_explicit_kind(&note.body).is_some(),
                    created_at: note.created_at.clone(),
                    edited_at: note.updated_at.unwrap_or(note.created_at),
                    summary: None,
                    confidence,
                    feedback_for: None,
                    feedback_request,
                    response_to,
                    ai_feedback: hotsheet_model::AiFeedback::from_legacy_text(&text),
                    human_edited: false,
                    // HS2-Z3SBRQ: the AI author a Hot Sheet comment records.
                    actor: note_trailer::parse_note_actor(&note.body),
                    text,
                }
            })
            .collect::<Vec<_>>();
        let latest_confidence = note_trailer::latest_confidence(status, &notes, None);
        let details = strip_transfer_markers(&body);
        // Same projection as Markdown tickets, details marker included (HS2-NVD36W).
        let feedback_needed = hotsheet_ticketing::wire::api_feedback_needed(&notes, &details);
        let group_labels = self.config.group_labels;
        ApiTicket {
            group: group_labels
                .then(|| crate::group_label::group_of(&issue.labels))
                .flatten(),
            connection_id: self.config.connection_id.clone(),
            native_id: native_id.clone(),
            qualified_id: format!("{}:{native_id}", self.config.connection_id),
            native_url: Some(issue.web_url),
            concurrency_token: Some(issue.updated_at.clone()),
            pending_operation_ids: Vec::new(),
            id: native_id.clone(),
            slug: format!("{}#{native_id}", self.config.project),
            title: issue.title,
            details,
            category,
            priority,
            status,
            started_phase: None,
            up_next: false,
            feedback_needed,
            needs_review: false,
            tags: issue
                .labels
                .into_iter()
                .filter(|label| {
                    !label.starts_with("category:")
                        && !label.starts_with("priority:")
                        && !label.starts_with("status:")
                        && !label.starts_with(trash::DELETED_FROM_PREFIX)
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
            verified_at: None,
            closed_at: issue.closed_at,
            // GitLab has one closed state. A Trash ticket keeps the reason it had before
            // Delete: Completed only when it was closed then (HS2-DBKM89).
            close_reason: if status == Status::Deleted {
                deleted_from
                    .is_some_and(trash::closes_issue)
                    .then_some(CloseReason::Completed)
            } else {
                (issue.state == "closed").then_some(CloseReason::Completed)
            },
            duplicate_of: None,
            copied_from: None,
            transfer_operation_id: transfer_marker(&body, "operation"),
            transferred_from: transfer_marker(&body, "source"),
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
                .assignees
                .into_iter()
                .map(|user| user.username)
                .collect(),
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

    fn unsupported<T>(&self, capability: &'static str) -> Result<T, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.config.connection_id.clone(),
            capability,
        })
    }
}

impl TicketProvider for GitLabProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        self.config.descriptor()
    }

    fn group_directory(&self) -> Result<hotsheet_ticketing::groups::GroupDirectory, ProviderError> {
        if !self.config.group_labels {
            return self.unsupported("groups");
        }
        // Every issue, Trash included: a label filter cannot select a prefix.
        Ok(crate::group_label::directory(
            self.list_issues(None)?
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
            || query.up_next_only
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
            .list_issues(query.updated_after.as_deref())?
            .into_iter()
            .map(|issue| self.ticket(issue, vec![]))
            .filter(|ticket| provider_text_matches(ticket, query.text.as_deref()))
            .filter(|ticket| hotsheet_ticketing::provider_group_matches(ticket, query))
            .filter(|ticket| query.status.is_none_or(|value| ticket.status == value))
            .filter(|ticket| {
                query
                    .collection
                    .is_none_or(|collection| collection.matches_status(ticket.status))
            })
            .filter(|ticket| query.priority.is_none_or(|value| ticket.priority == value))
            .filter(|ticket| {
                query
                    .category
                    .as_deref()
                    .is_none_or(|value| ticket.category == value)
            })
            .filter(|ticket| query.tags.iter().all(|tag| ticket.tags.contains(tag)))
            .filter(|ticket| !query.open_only || ticket.close_reason.is_none())
            .filter(|ticket| {
                query
                    .close_reason
                    .is_none_or(|value| ticket.close_reason == Some(value))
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
                    hotsheet_ticketing::timestamp_in_range(&ticket.created_at, Some(value), None)
                })
            })
            .filter(|ticket| {
                query.created_before.as_deref().is_none_or(|value| {
                    hotsheet_ticketing::timestamp_in_range(&ticket.created_at, None, Some(value))
                })
            })
            .filter(|ticket| {
                query.updated_after.as_deref().is_none_or(|value| {
                    hotsheet_ticketing::timestamp_in_range(&ticket.updated_at, Some(value), None)
                })
            })
            .filter(|ticket| {
                query.updated_before.as_deref().is_none_or(|value| {
                    hotsheet_ticketing::timestamp_in_range(&ticket.updated_at, None, Some(value))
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
        let (issues, next_cursor) =
            self.issue_page(cursor, query.updated_after.as_deref(), limit)?;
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

    /// Value keyset (HS2-74H84S). Only ascending creation order is natively keyset-safe:
    /// GitLab orders issue iids numerically while the checkout `id` order compares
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
        keyset_page_from_native_pages(query, after, resume, limit, |cursor| {
            let (issues, next) =
                self.issue_page(cursor, query.updated_after.as_deref(), NATIVE_KEYSET_PAGE)?;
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
            let (issues, next) = self.issue_page(cursor.as_deref(), None, 100)?;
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
            .list_issues(None)?
            .into_iter()
            .find(|issue| {
                transfer_marker(
                    issue.description.as_deref().unwrap_or_default(),
                    "operation",
                )
                .as_deref()
                    == Some(operation_id)
            })
            .map(|issue| self.ticket(issue, vec![])))
    }

    fn get(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        let mut ticket = self.ticket(self.issue(native_id)?, self.notes(native_id)?);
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
        // HS2-K9H38S: no native Up Next mapping; reject rather than read back `false`.
        if draft.up_next {
            return self.unsupported("up_next");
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
        let mut description = draft.details;
        if let Some(transfer) = draft.transfer {
            description.push_str(&format!(
                "\n\n<!-- hotsheet-transfer {} -->",
                json!({"operation":transfer.operation_id,"source":transfer.source.qualified()})
            ));
        }
        let response = self.request(
            "POST",
            &self.endpoint("issues"),
            Some(&json!({
                "title":draft.title,"description":description,
                // HS2-3B895S: Started and Backlog round-trip through the same labels update writes.
                "labels":self.with_group_labels(
                    mapped_labels(&draft.category, draft.priority, &draft.tags, Some(draft.status)),
                    &[],
                    group.as_ref(),
                ).join(",")
            })),
        )?;
        Ok(self.ticket(self.json(response)?, vec![]))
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
        // HS2-K9H38S: clearing is the only state these issues can hold, so `false` is honest.
        if patch.up_next == Some(true) {
            return self.unsupported("up_next");
        }
        let read_started = Instant::now();
        let current = self.issue(native_id)?;
        timing.remote_read = read_started.elapsed();
        let token_started = Instant::now();
        if patch
            .expected_token
            .as_deref()
            .is_some_and(|value| value != current.updated_at)
        {
            return Err(ProviderError::Conflict {
                ticket: format!("{}:{native_id}", self.config.connection_id),
                message: hotsheet_ticketing::provider::ISSUE_CHANGED_SINCE_READ.into(),
            });
        }
        timing.token_check = token_started.elapsed();
        if patch
            .blocked_by
            .as_ref()
            .is_some_and(|value| !value.is_empty())
        {
            return self.unsupported("dependencies");
        }
        let normalized = self.ticket(current.clone(), vec![]);
        let category = patch.category.unwrap_or(normalized.category);
        let priority = patch.priority.unwrap_or(normalized.priority);
        let tags = patch.tags.unwrap_or(normalized.tags);
        let status = patch.status.unwrap_or(normalized.status);
        let labels = if status == Status::Deleted {
            // Delete moves the issue to Trash and keeps what Restore needs (HS2-DBKM89).
            let previous = if normalized.status == Status::Deleted {
                trash::deleted_from(&current.labels)
            } else {
                Some(normalized.status)
            };
            trash::trashed_labels(&category, priority, &tags, previous)
        } else {
            mapped_labels(&category, priority, &tags, Some(status))
        };
        // Trash keeps the group label too, so Restore returns the ticket to its group.
        let labels = self.with_group_labels(labels, &current.labels, group.as_ref());
        let mut description = patch
            .details
            .unwrap_or_else(|| current.description.clone().unwrap_or_default());
        if let Some(suffix) = transfer_suffix(current.description.as_deref().unwrap_or_default())
            && !description.contains("<!-- hotsheet-transfer ")
        {
            description.push_str(&suffix);
        }
        let write_started = Instant::now();
        let response = self.request(
            "PUT",
            &self.endpoint(&format!("issues/{native_id}")),
            Some(&json!({
                "title":patch.title.unwrap_or(current.title), "description":description,
                "labels":labels.join(","),
                "state_event": if trash::closes_issue(status) { "close" } else { "reopen" }
            })),
        )?;
        timing.remote_write = write_started.elapsed();
        let ack_started = Instant::now();
        let ticket = self.ticket(self.json(response)?, vec![]);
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
        let note_marker = note_trailer::note_marker(ctx.generated_id);
        if self
            .notes(native_id)?
            .iter()
            .any(|note| note.body.contains(&note_marker))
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
            &self.endpoint(&format!("issues/{native_id}/notes")),
            Some(&json!({ "body": body })),
        )?;
        self.get(native_id)
    }

    fn add_attachment(
        &self,
        native_id: &str,
        attachment: hotsheet_ticketing::wire::ApiAttachment,
        bytes: Vec<u8>,
    ) -> Result<ApiTicket, ProviderError> {
        self.add_upload_attachment(native_id, attachment, bytes)
    }

    fn attachment_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        self.upload_bytes(native_id, attachment_id, true)
    }

    fn attachment_original_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        self.upload_bytes(native_id, attachment_id, false)
    }

    fn set_attachment_markup(
        &self,
        native_id: &str,
        attachment_id: &str,
        expected_revision: Option<&str>,
        markup: hotsheet_ticketing::store::AttachmentMarkup,
    ) -> Result<ApiTicket, ProviderError> {
        self.update_upload_markup(native_id, attachment_id, expected_revision, markup)
    }

    fn close(
        &self,
        native_id: &str,
        _: Timestamp,
        reason: CloseReason,
        duplicate_of: Option<String>,
    ) -> Result<ApiTicket, ProviderError> {
        // HS2-28BZE5: GitLab records no close reason; refuse instead of dropping it.
        hotsheet_ticketing::provider::check_close_capability(
            self,
            reason,
            duplicate_of.as_deref(),
        )?;
        let response = self.request(
            "PUT",
            &self.endpoint(&format!("issues/{native_id}")),
            Some(&json!({"state_event":"close"})),
        )?;
        Ok(self.ticket(self.json(response)?, vec![]))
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
        let _ = (native_id, assignees, reviews);
        self.unsupported("assignment requires provider-native numeric user ids")
    }

    fn assign_current_user(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        let response = self.request(
            "GET",
            &format!("{}/user", self.config.api_base.trim_end_matches('/')),
            None,
        )?;
        let credential: GitLabCredentialUser = self.json(response)?;
        if credential.id == 0 {
            return self.unsupported("current credential user id");
        }
        let current = self.issue(native_id)?;
        let mut ids = current
            .assignees
            .iter()
            .map(|user| user.id)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| ProviderError::Unsupported {
                connection_id: self.config.connection_id.clone(),
                capability: "complete numeric assignee ids",
            })?;
        if ids.contains(&credential.id) {
            return self.get(native_id);
        }
        ids.push(credential.id);
        let response = self.request(
            "PUT",
            &self.endpoint(&format!("issues/{native_id}")),
            Some(&json!({"assignee_ids":ids})),
        )?;
        let issue: GitLabIssue = self.json(response)?;
        Ok(self.ticket(issue, vec![]))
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

#[derive(Debug, Clone, Deserialize)]
struct GitLabIssue {
    iid: u64,
    title: String,
    description: Option<String>,
    state: String,
    web_url: String,
    created_at: String,
    updated_at: String,
    closed_at: Option<String>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    assignees: Vec<GitLabUser>,
}

#[derive(Debug, Clone, Deserialize)]
struct GitLabUser {
    #[serde(default)]
    id: Option<u64>,
    username: String,
}

#[derive(Debug, Deserialize)]
struct GitLabCredentialUser {
    id: u64,
}

#[derive(Debug, Deserialize)]
struct GitLabStateEvent {
    state: String,
    created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GitLabNote {
    id: u64,
    body: String,
    created_at: String,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    system: bool,
}

fn capabilities(groups: bool) -> ProviderCapabilities {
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
        // Native project uploads linked from marked notes (HS2-ENHE8K). The original upload
        // is immutable; crop and annotations rewrite only the marker note.
        attachments: true,
        attachment_edit: false,
        attachment_delete: false,
        attachment_crop: true,
        assignment: false,
        review_requests: false,
        dependencies: false,
        up_next: false,
        close_reasons: false,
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
        // HS2-SGQ183: no authenticated host subscription is implemented yet.
        watch: false,
        provider_idempotency: false,
        query_fields: [
            "status",
            "priority",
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

fn validate_iid(value: &str) -> Result<(), ProviderError> {
    value
        .parse::<u64>()
        .map(|_| ())
        .map_err(|_| ProviderError::InvalidNativeId {
            provider: "gitlab",
            id: value.into(),
        })
}

fn encode_path(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn rate_limited(response: &HttpResponse) -> bool {
    response.headers.contains_key("retry-after")
        || response
            .headers
            .get("ratelimit-remaining")
            .is_some_and(|value| value == "0")
}

fn parse_priority(value: &str) -> Option<Priority> {
    common::parse_priority(ProviderHttpPolicy::GitLab, value)
}
fn priority_name(value: Priority) -> &'static str {
    common::priority_name(ProviderHttpPolicy::GitLab, value)
}
fn mapped_label(labels: &[String], prefix: &str) -> Option<String> {
    labels
        .iter()
        .find_map(|label| label.strip_prefix(prefix).map(str::to_string))
}
fn mapped_labels(
    category: &str,
    priority: Priority,
    tags: &[String],
    status: Option<Status>,
) -> Vec<String> {
    let mut labels = tags.to_vec();
    labels.push(format!("category:{category}"));
    labels.push(format!("priority:{}", priority_name(priority)));
    if status == Some(Status::Started) {
        labels.push("status:started".into())
    }
    if status == Some(Status::Backlog) {
        labels.push("status:backlog".into())
    }
    labels.sort();
    labels.dedup();
    labels
}
#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_sync::LockExt;
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    #[test]
    fn hs2_bpkm76_gitlab_current_credential_assignment_preserves_existing_user() {
        let mut before = issue(9, "example");
        before["assignees"] = json!([{"id":4,"username":"existing"}]);
        let mut after = before.clone();
        after["assignees"] = json!([{"id":4,"username":"existing"},{"id":7,"username":"current"}]);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"id":7})),
                    response(200, before),
                    response(200, after),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let provider = provider(fake.clone());
        assert!(!provider.descriptor().capabilities.advisory_claims);
        let ticket = provider.assign_current_user("9").unwrap();
        assert_eq!(ticket.assignees, vec!["existing", "current"]);
        let requests = fake.requests.lock_or_recover();
        assert!(requests[0].1.ends_with("/user"));
        assert_eq!(requests[2].3, Some(json!({"assignee_ids":[4,7]})));
    }

    #[test]
    fn hs2_bpkm76_gitlab_missing_existing_numeric_id_refuses_without_write() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!({"id":7})),
                    response(200, issue(9, "example")),
                ]
                .into(),
            ),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake.clone()).assign_current_user("9"),
            Err(ProviderError::Unsupported { .. })
        ));
        assert!(
            fake.requests
                .lock_or_recover()
                .iter()
                .all(|request| request.0 == "GET")
        );
    }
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
        HttpResponse {
            status,
            headers: HashMap::new(),
            body: body.to_string(),
        }
    }
    fn issue(iid: u64, title: &str) -> Value {
        json!({"iid":iid,"title":title,"description":"body","state":"opened","web_url":format!("https://gitlab.test/acme/repo/-/issues/{iid}"),"created_at":"2026-08-26T00:00:00Z","updated_at":"2026-08-26T00:01:00Z","closed_at":null,"labels":["category:bug","priority:high","customer"],"assignees":[{"username":"dev"}]})
    }
    fn provider(fake: Arc<Fake>) -> GitLabProvider {
        GitLabProvider::new(
            GitLabConfig {
                connection_id: "gitlab-main".into(),
                project: "acme/repo".into(),
                api_base: "https://gitlab.test/api/v4".into(),
                token: "token".into(),
                oauth: false,
                default: false,
                group_labels: false,
            },
            fake,
        )
    }

    #[test]
    fn hs2_vydgsk_gitlab_list_and_fallback_pages_filter_before_paging() {
        use hotsheet_ticketing::{SortKey, TicketCollection};

        let open = issue(1, "Queue fixture");
        let mut backlog = issue(2, "Backlog fixture");
        backlog["labels"] = json!(["status:backlog"]);
        let mut trash = issue(3, "Deleted fixture");
        trash["labels"] = json!([trash::TRASH_LABEL]);
        trash["state"] = json!("closed");
        let issues = json!([open, backlog, trash]);
        let ids = |items: Vec<ApiTicket>| {
            let mut ids = items
                .into_iter()
                .map(|ticket| ticket.native_id)
                .collect::<Vec<_>>();
            ids.sort();
            ids
        };
        for (collection, expected) in [
            (TicketCollection::Queue, &["1"][..]),
            (TicketCollection::Archive, &[][..]),
            (TicketCollection::Trash, &["3"][..]),
            (TicketCollection::All, &["1", "2"][..]),
        ] {
            let fake = Arc::new(Fake {
                responses: Mutex::new((0..3).map(|_| response(200, issues.clone())).collect()),
                ..Default::default()
            });
            let gitlab = provider(fake);
            let query = TicketQuery {
                collection: Some(collection),
                sort: SortKey::Title,
                text: Some("fixture".into()),
                ..Default::default()
            };
            assert_eq!(
                ids(gitlab.query(&query).unwrap()),
                expected,
                "{collection:?}"
            );
            let page = gitlab.query_page(&query, None, 10).unwrap();
            assert_eq!(ids(page.items), expected, "offset page {collection:?}");
            assert!(page.next_cursor.is_none());
            let page = gitlab.query_after(&query, None, None, 10).unwrap();
            assert_eq!(
                ids(page.items.into_iter().map(|item| item.ticket).collect()),
                expected,
                "keyset {collection:?}"
            );
            assert!(page.exhausted);
        }
    }

    /// HS2-28BZE5: GitLab records no close reason, so a `not_planned`, `works_as_designed`, `obsolete` or duplicate
    /// close is refused before any request instead of reading back as completed; a plain
    /// completed close still closes the issue.
    #[test]
    fn hs2_28bze5_gitlab_refuses_close_reasons_it_cannot_record() {
        let mut closed = issue(9, "example");
        closed["state"] = json!("closed");
        closed["closed_at"] = json!("2026-08-26T00:02:00Z");
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![response(200, closed)].into()),
            ..Default::default()
        });
        let gitlab = provider(fake.clone());
        assert!(!gitlab.descriptor().capabilities.close_reasons);
        let at = Timestamp::new("2026-08-26T00:02:00Z");
        for (reason, duplicate) in [
            (CloseReason::NotPlanned, None),
            (CloseReason::WorksAsDesigned, None),
            (CloseReason::Obsolete, None),
            (CloseReason::Duplicate, Some("github-main:12".to_owned())),
            (CloseReason::Completed, Some("github-main:12".to_owned())),
        ] {
            assert!(
                matches!(
                    gitlab.close("9", at.clone(), reason, duplicate),
                    Err(ProviderError::Unsupported {
                        capability: "close_reasons",
                        ..
                    })
                ),
                "{reason:?}"
            );
        }
        assert!(
            fake.requests.lock_or_recover().is_empty(),
            "nothing was written"
        );
        let ticket = gitlab.close("9", at, CloseReason::Completed, None).unwrap();
        assert_eq!(ticket.close_reason, Some(CloseReason::Completed));
        let requests = fake.requests.lock_or_recover();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].3, Some(json!({"state_event":"close"})));
    }

    /// HS2-6QJ59C: GitLab receives a UTC `updated_after` on every page, and rows are
    /// kept by instant.
    #[test]
    fn hs2_6qj59c_updated_after_is_utc_natively_and_by_instant_locally() {
        let at = |iid: u64, updated: &str| {
            let mut row = issue(iid, "row");
            row["updated_at"] = json!(updated);
            row
        };
        let rows = json!([
            at(1, "2026-08-01T03:00:00.000Z"),
            at(2, "2026-08-01T01:00:00.000Z"),
            at(3, "2026-08-01T05:00:00.000+02:00"),
        ]);
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![response(200, rows)].into()),
            requests: Mutex::new(vec![]),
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
        assert_eq!(ids, ["1", "3"]);
        let requests = fake.requests.lock_or_recover();
        assert!(requests[0].1.contains("updated_after=2026-08-01T02:00:00Z"));
        assert!(!requests[0].1.contains('+'));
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
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!([])),
                    response(201, json!({"id":5})),
                    response(200, issue(7, "Synthetic question")),
                    response(
                        200,
                        json!([
                            {"id":5,"body":composed,"created_at":"2026-08-26T00:02:00Z"},
                            {"id":6,"body":"Use A","created_at":"2026-08-26T00:03:00Z"}
                        ]),
                    ),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let gitlab = provider(fake.clone());
        let ticket = gitlab
            .add_note_with_metadata(
                "7",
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
        let post = requests.iter().find(|request| request.0 == "POST").unwrap();
        assert_eq!(post.3.as_ref().unwrap()["body"], composed);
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

    #[test]
    fn hs2_2yam7f_malformed_gitlab_json_remains_a_conflict() {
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
            provider(fake).issue("42"),
            Err(ProviderError::Conflict { message, .. })
                if message.starts_with("invalid GitLab response:")
        ));
    }

    /// HS2-5YNASC: a scored note is written as a `Confidence: NN%` trailer, read back into
    /// `confidence`, and a retry with the same note id does not post twice.
    #[test]
    fn hs2_cv5nmc_explicit_kind_roundtrip_and_kind_edit_refusal() {
        let note_id = hotsheet_model::Ulid::new();
        let score = hotsheet_model::Confidence::new(64).unwrap();
        let written = note_trailer::compose_explicit_feedback_comment(
            "not FEEDBACK NEEDED",
            Some(score),
            note_id,
            NoteKind::Regular,
            None,
            true,
        );
        let mut closed = issue(7, "closed");
        closed["state"] = json!("closed");
        let notes = json!([
            {"id":5,"body":written,"created_at":"2026-08-26T00:02:00Z"},
            {"id":6,"body":"closed\n\nConfidence: 10%","created_at":"2026-08-26T00:03:00Z","system":true}
        ]);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!([])),
                    response(201, json!({"id":5})),
                    response(200, closed.clone()),
                    response(200, notes.clone()),
                    // A scored closed issue reads its reopen history (HS2-N3RMTV): none.
                    response(
                        200,
                        json!([{"state":"closed","created_at":"2026-08-26T00:04:00Z"}]),
                    ),
                    // The retry finds its marker and only re-reads the issue.
                    response(200, notes.clone()),
                    response(200, closed),
                    response(200, notes),
                    response(200, json!([])),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let gitlab = provider(fake.clone());
        assert!(gitlab.supports_note_confidence());
        assert!(!gitlab.descriptor().capabilities.note_kind_edit);
        // HS2-J4G9GB: linking an existing note is explicitly unsupported, never silent.
        assert!(!gitlab.descriptor().capabilities.note_response_link);
        assert!(matches!(
            gitlab.edit_note_with_metadata(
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
            gitlab.edit_note_with_metadata(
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

        let add = || {
            gitlab
                .add_note_with_metadata(
                    "7",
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
                .unwrap()
        };
        let ticket = add();
        assert_eq!(ticket.notes.len(), 1, "system notes stay hidden");
        assert_eq!(ticket.notes[0].text, "not FEEDBACK NEEDED");
        assert_eq!(ticket.notes[0].kind, NoteKind::Regular);
        assert!(ticket.notes[0].kind_explicit);
        assert!(!ticket.notes[0].feedback_request);
        assert_eq!(ticket.notes[0].confidence, Some(64));
        assert_eq!(ticket.latest_confidence, Some(64));
        assert_eq!(add().notes[0].confidence, Some(64));
        assert!(
            fake.requests.lock_or_recover()[4]
                .1
                .ends_with("/issues/7/resource_state_events?per_page=100&page=1")
        );
        let requests = fake.requests.lock_or_recover();
        let posts = requests
            .iter()
            .filter(|request| request.0 == "POST")
            .collect::<Vec<_>>();
        assert_eq!(posts.len(), 1);
        assert_eq!(
            posts[0].3.as_ref().unwrap()["body"],
            format!(
                "not FEEDBACK NEEDED\n\nConfidence: 64%\n\n<!-- hotsheet-note-id:{note_id} -->\n<!-- hotsheet-note-kind:regular -->"
            )
        );
    }

    #[test]
    fn note_confidence_round_trips_through_a_note_trailer() {
        let note_id = hotsheet_model::Ulid::new();
        let score = hotsheet_model::Confidence::new(64).unwrap();
        let written = note_trailer::compose_comment("Re-verified.", Some(score), note_id);
        let mut closed = issue(7, "closed");
        closed["state"] = json!("closed");
        let notes = json!([
            {"id":5,"body":written,"created_at":"2026-08-26T00:02:00Z"},
            {"id":6,"body":"closed\n\nConfidence: 10%","created_at":"2026-08-26T00:03:00Z","system":true}
        ]);
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, json!([])),
                    response(201, json!({"id":5})),
                    response(200, closed.clone()),
                    response(200, notes.clone()),
                    // A scored closed issue reads its reopen history (HS2-N3RMTV): none.
                    response(
                        200,
                        json!([{"state":"closed","created_at":"2026-08-26T00:04:00Z"}]),
                    ),
                    // The retry finds its marker and only re-reads the issue.
                    response(200, notes.clone()),
                    response(200, closed),
                    response(200, notes),
                    response(200, json!([])),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let gitlab = provider(fake.clone());
        assert!(gitlab.supports_note_confidence());
        let add = || {
            gitlab
                .add_note_with_metadata(
                    "7",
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
                    "Re-verified.".into(),
                )
                .unwrap()
        };
        let ticket = add();
        assert_eq!(ticket.notes.len(), 1, "system notes stay hidden");
        assert_eq!(ticket.notes[0].text, "Re-verified.");
        assert_eq!(ticket.notes[0].confidence, Some(64));
        assert_eq!(ticket.latest_confidence, Some(64));
        assert_eq!(add().notes[0].confidence, Some(64));
        assert!(
            fake.requests.lock_or_recover()[4]
                .1
                .ends_with("/issues/7/resource_state_events?per_page=100&page=1")
        );
        let requests = fake.requests.lock_or_recover();
        let posts = requests
            .iter()
            .filter(|request| request.0 == "POST")
            .collect::<Vec<_>>();
        assert_eq!(posts.len(), 1);
        assert_eq!(
            posts[0].3.as_ref().unwrap()["body"],
            format!("Re-verified.\n\nConfidence: 64%\n\n<!-- hotsheet-note-id:{note_id} -->")
        );
    }

    #[test]
    fn maps_and_paginates_gitlab_issues_with_private_token() {
        let mut first = response(200, json!([issue(1, "one")]));
        first.headers.insert("x-next-page".into(), "2".into());
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![first, response(200, json!([issue(2, "two")]))].into()),
            ..Default::default()
        });
        let tickets = provider(fake.clone())
            .query(&TicketQuery::default())
            .unwrap();
        assert_eq!(
            tickets
                .iter()
                .map(|t| t.qualified_id.as_str())
                .collect::<Vec<_>>(),
            ["gitlab-main:1", "gitlab-main:2"]
        );
        assert_eq!(tickets[0].category, "bug");
        assert_eq!(tickets[0].priority, Priority::High);
        assert_eq!(tickets[0].tags, ["customer"]);
        let requests = fake.requests.lock_or_recover();
        assert!(requests[0].1.contains("projects/acme%2Frepo/issues"));
        assert!(
            requests[0]
                .2
                .iter()
                .any(|(k, v)| k == "PRIVATE-TOKEN" && v == "token")
        );
    }

    #[test]
    fn native_page_returns_x_next_page_without_fetching_it() {
        let mut first = response(200, json!([issue(1, "one")]));
        first.headers.insert("x-next-page".into(), "2".into());
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![first].into()),
            ..Default::default()
        });
        let page = provider(fake.clone())
            .query_page(&TicketQuery::default(), None, 100)
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.next_cursor.as_deref(), Some("2"));
        assert_eq!(fake.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn gitlab_concurrency_and_rate_limit_are_typed() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![response(200, issue(9, "remote"))].into()),
            ..Default::default()
        });
        let error = provider(fake)
            .update(
                "9",
                Timestamp::new("x"),
                ProviderPatch {
                    expected_token: Some("stale".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(error, ProviderError::Conflict { .. }));
        let mut limited = response(429, json!({"message":"slow down"}));
        limited.headers.insert("retry-after".into(), "12".into());
        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![limited].into()),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake).get("1"),
            Err(ProviderError::RateLimited {
                retry_after_seconds: Some(12),
                ..
            })
        ));

        let fake = Arc::new(Fake {
            responses: Mutex::new(vec![response(403, json!({"message":"forbidden"}))].into()),
            ..Default::default()
        });
        assert!(matches!(
            provider(fake).get("1"),
            Err(ProviderError::Authentication { .. })
        ));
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

    /// HS2-3B895S: an initial status GitLab can represent round-trips through the same
    /// `status:` labels update writes, instead of silently landing as Not Started.
    #[test]
    fn hs2_3b895s_gitlab_create_preserves_initial_status() {
        for (status, label) in [
            (Status::NotStarted, None),
            (Status::Started, Some("status:started")),
            (Status::Backlog, Some("status:backlog")),
        ] {
            let mut created = issue(5, "Initial status");
            if let Some(label) = label {
                created["labels"] = json!(["category:task", "priority:default", label]);
            }
            let fake = Arc::new(Fake {
                responses: Mutex::new(vec![response(201, created)].into()),
                ..Default::default()
            });
            let ticket = provider(fake.clone())
                .create(
                    MutationContext {
                        now: Timestamp::new("x"),
                        generated_id: hotsheet_model::Ulid::new(),
                    },
                    status_draft(status),
                )
                .unwrap();
            assert_eq!(ticket.status, status);
            let requests = fake.requests.lock_or_recover();
            assert_eq!(requests.len(), 1);
            let labels = requests[0].3.as_ref().unwrap()["labels"]
                .as_str()
                .unwrap()
                .split(',')
                .map(str::to_owned)
                .collect::<Vec<_>>();
            assert_eq!(
                labels
                    .iter()
                    .filter(|l| l.starts_with("status:"))
                    .cloned()
                    .collect::<Vec<_>>(),
                label.map(str::to_owned).into_iter().collect::<Vec<_>>(),
                "{status:?}"
            );
        }
    }

    #[test]
    fn hs2_k9h38s_up_next_writes_are_explicitly_unsupported() {
        let fake = Arc::new(Fake::default());
        let provider = provider(fake.clone());
        assert!(!provider.descriptor().capabilities.up_next);
        assert!(matches!(
            provider.create(
                MutationContext {
                    now: Timestamp::new("x"),
                    generated_id: hotsheet_model::Ulid::new(),
                },
                ProviderDraft {
                    group: None,
                    title: "Queued".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: true,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            ),
            Err(ProviderError::Unsupported {
                capability: "up_next",
                ..
            })
        ));
        assert!(matches!(
            provider.update(
                "9",
                Timestamp::new("x"),
                ProviderPatch {
                    up_next: Some(true),
                    ..Default::default()
                },
            ),
            Err(ProviderError::Unsupported {
                capability: "up_next",
                ..
            })
        ));
        // Both refusals happen before any remote request.
        assert!(fake.requests.lock_or_recover().is_empty());
        // Clearing matches the only state these issues hold, so it is not refused; with no
        // scripted response it reaches the transport instead.
        assert!(!matches!(
            provider.update(
                "9",
                Timestamp::new("x"),
                ProviderPatch {
                    up_next: Some(false),
                    ..Default::default()
                },
            ),
            Err(ProviderError::Unsupported { .. })
        ));
        assert_eq!(fake.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn blocked_reason_updates_are_explicitly_unsupported() {
        let fake = Arc::new(Fake::default());
        let provider = provider(fake.clone());
        for blocked_reason in [Some(Some("waiting".into())), Some(None)] {
            assert!(matches!(
                provider.update(
                    "9",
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
            let result = provider.update("9", Timestamp::new("2026-11-01T00:00:00Z"), patch);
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
                    "9",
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
    fn gitlab_applies_date_bounds_after_incremental_fetch() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![response(200, json!([issue(1, "one"), issue(2, "two")]))].into(),
            ),
            ..Default::default()
        });
        let mut second = issue(2, "two");
        second["created_at"] = json!("2026-08-27T00:00:00Z");
        second["updated_at"] = json!("2026-08-27T00:01:00Z");
        fake.responses.lock_or_recover().clear();
        fake.responses
            .lock_or_recover()
            .push_back(response(200, json!([issue(1, "one"), second])));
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
            ["1"]
        );
    }

    #[test]
    fn gitlab_declares_unsupported_assignment_and_dependencies() {
        let fake = Arc::new(Fake::default());
        let provider = provider(fake);
        assert!(!provider.descriptor().capabilities.assignment);
        assert!(matches!(
            provider.assign("1", Timestamp::new("x"), Some(vec!["dev".into()]), vec![]),
            Err(ProviderError::Unsupported { .. })
        ));
    }

    #[test]
    #[ignore = "reads a real GitLab project; set HOTSHEET_GITLAB_LIVE_PROJECT and HOTSHEET_GITLAB_LIVE_TOKEN"]
    fn gitlab_live_contract_drift() {
        let connection = ProviderConnection {
            id: "gitlab-live".into(),
            provider: "gitlab".into(),
            locator: std::env::var("HOTSHEET_GITLAB_LIVE_PROJECT").expect("live project"),
            name: None,
            default: false,
            settings: json!({"api_base":std::env::var("HOTSHEET_GITLAB_LIVE_API_BASE").unwrap_or_else(|_|"https://gitlab.com/api/v4".into())}),
            disabled: false,
        };
        let provider = GitLabProvider::live(
            GitLabConfig::from_connection(
                &connection,
                crate::live_credentials::live_token("HOTSHEET_GITLAB_LIVE_TOKEN"),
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

    /// HS2-7D9BPK: the reopen-history bound against real `resource_state_events`. Writes to
    /// the live project (creates, scores, closes, reopens, re-closes one issue), so it also
    /// requires `HOTSHEET_GITLAB_LIVE_WRITE=1`.
    #[test]
    #[ignore = "creates and closes a real GitLab issue; set HOTSHEET_GITLAB_LIVE_PROJECT, HOTSHEET_GITLAB_LIVE_TOKEN and HOTSHEET_GITLAB_LIVE_WRITE=1"]
    fn gitlab_live_reopen_bounds_latest_confidence() {
        assert_eq!(
            std::env::var("HOTSHEET_GITLAB_LIVE_WRITE").as_deref(),
            Ok("1"),
            "write access to the live project must be opted into"
        );
        let connection = ProviderConnection {
            id: "gitlab-live".into(),
            provider: "gitlab".into(),
            locator: std::env::var("HOTSHEET_GITLAB_LIVE_PROJECT").expect("live project"),
            name: None,
            default: false,
            settings: json!({"api_base":std::env::var("HOTSHEET_GITLAB_LIVE_API_BASE").unwrap_or_else(|_|"https://gitlab.com/api/v4".into())}),
            disabled: false,
        };
        let provider = GitLabProvider::live(
            GitLabConfig::from_connection(
                &connection,
                crate::live_credentials::live_token("HOTSHEET_GITLAB_LIVE_TOKEN"),
            )
            .unwrap(),
        );
        let now = || Timestamp::new("2026-08-26T00:00:00Z");
        let ctx = || MutationContext {
            now: now(),
            generated_id: hotsheet_model::Ulid::new(),
        };
        let created = provider
            .create(
                ctx(),
                ProviderDraft {
                    group: None,
                    title: format!("Hot Sheet reopen live test {}", hotsheet_model::Ulid::new()),
                    category: "test".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details:
                        "Created by an opt-in Hot Sheet provider validation; closed automatically."
                            .into(),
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
        let id = created.native_id.clone();
        let score = |value: u64| NoteMetadataInput {
            kind_explicit: false,
            human_edited: false,
            summary: None,
            confidence: Some(hotsheet_model::Confidence::new(value).unwrap()),
            actor: None,
            ai_feedback: None,
            response_to: None,
        };
        let set_status = |status| {
            std::thread::sleep(std::time::Duration::from_millis(1100));
            provider
                .update(
                    &id,
                    now(),
                    ProviderPatch {
                        status: Some(status),
                        ..Default::default()
                    },
                )
                .unwrap();
        };
        provider
            .add_note_with_metadata(
                &id,
                ctx(),
                NoteKind::Regular,
                score(77),
                "first cycle".into(),
            )
            .unwrap();
        set_status(Status::Completed);
        assert_eq!(provider.get(&id).unwrap().latest_confidence, Some(77));
        set_status(Status::NotStarted);
        set_status(Status::Completed);
        assert_eq!(
            provider.get(&id).unwrap().latest_confidence,
            None,
            "a reopen discards the earlier cycle's score"
        );
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let rescored = provider
            .add_note_with_metadata(
                &id,
                ctx(),
                NoteKind::Regular,
                score(88),
                "second cycle".into(),
            )
            .unwrap();
        assert_eq!(rescored.latest_confidence, Some(88));
    }

    fn scored_note(id: u64, score: u64, created_at: &str) -> Value {
        let body = note_trailer::compose_comment(
            "Done.",
            Some(hotsheet_model::Confidence::new(score).unwrap()),
            hotsheet_model::Ulid::new(),
        );
        json!({"id": id, "body": body, "created_at": created_at})
    }

    /// HS2-N3RMTV: complete (scored) → reopen → re-complete without a new score reports no
    /// confidence; a score written after the reopen wins. The `reopened` state event is on
    /// the page `x-next-page` points at.
    #[test]
    fn latest_confidence_is_bounded_by_the_latest_reopened_state_event() {
        let mut closed = issue(7, "closed");
        closed["state"] = json!("closed");
        let mut first_page = response(
            200,
            json!([{"state":"closed","created_at":"2026-08-26T01:00:00.000Z"}]),
        );
        first_page.headers.insert("x-next-page".into(), "2".into());
        let second_page = || {
            response(
                200,
                json!([
                    {"state":"reopened","created_at":"2026-08-26T02:00:00.000Z"},
                    {"state":"closed","created_at":"2026-08-26T03:00:00.000Z"}
                ]),
            )
        };
        let old = scored_note(5, 80, "2026-08-26T00:30:00.000Z");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, closed.clone()),
                    response(200, json!([old.clone()])),
                    first_page.clone(),
                    second_page(),
                    response(200, closed),
                    response(
                        200,
                        json!([old, scored_note(6, 70, "2026-08-26T02:30:00.000Z")]),
                    ),
                    first_page,
                    second_page(),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let gitlab = provider(fake.clone());
        assert_eq!(gitlab.get("7").unwrap().latest_confidence, None);
        assert_eq!(gitlab.get("7").unwrap().latest_confidence, Some(70));
        let requests = fake.requests.lock_or_recover();
        assert!(
            requests[3]
                .1
                .ends_with("resource_state_events?per_page=100&page=2")
        );
        assert_eq!(requests.len(), 8);
    }

    fn plain_notes(from: u64, count: u64) -> Vec<Value> {
        (from..from + count)
            .map(|id| json!({"id": id, "body": format!("note {id}"), "created_at": "2026-08-26T00:00:00.000Z"}))
            .collect()
    }

    fn paged(body: Value, next: Option<&str>) -> HttpResponse {
        let mut page = response(200, body);
        if let Some(next) = next {
            page.headers.insert("x-next-page".into(), next.into());
        }
        page
    }

    /// HS2-9GS5TS: notes past the first 100 are read by following `x-next-page`, so the newest
    /// scored note still sets `latest_confidence`; an empty `x-next-page` ends the list.
    #[test]
    fn detail_read_follows_note_pages_to_the_newest_scored_note() {
        let mut closed = issue(7, "closed");
        closed["state"] = json!("closed");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, closed),
                    paged(json!(plain_notes(1, 100)), Some("2")),
                    paged(
                        json!([scored_note(101, 75, "2026-08-26T05:00:00.000Z")]),
                        Some(""),
                    ),
                    response(200, json!([])),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let ticket = provider(fake.clone()).get("7").unwrap();
        assert_eq!(ticket.notes.len(), 101);
        assert_eq!(ticket.latest_confidence, Some(75));
        let requests = fake.requests.lock_or_recover();
        assert!(
            requests[1]
                .1
                .ends_with("/issues/7/notes?per_page=100&page=1")
        );
        assert!(
            requests[2]
                .1
                .ends_with("/issues/7/notes?per_page=100&page=2")
        );
        assert_eq!(requests.len(), 4);
    }

    /// The `add_note` retry finds its idempotency marker on the second page and posts nothing.
    #[test]
    fn add_note_retry_finds_its_marker_past_the_first_note_page() {
        let note_id = hotsheet_model::Ulid::new();
        let marker = json!({
            "id": 101,
            "body": format!("Done.\n\n{}", note_trailer::note_marker(note_id)),
            "created_at": "2026-08-26T05:00:00.000Z"
        });
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    paged(json!(plain_notes(1, 100)), Some("2")),
                    paged(json!([marker.clone()]), None),
                    response(200, issue(7, "retried")),
                    paged(json!(plain_notes(1, 100)), Some("2")),
                    paged(json!([marker]), None),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let ticket = provider(fake.clone())
            .add_note(
                "7",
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
    fn unscored_or_open_issues_skip_the_state_event_request() {
        let mut closed = issue(7, "closed");
        closed["state"] = json!("closed");
        let fake = Arc::new(Fake {
            responses: Mutex::new(
                vec![
                    response(200, issue(7, "open")),
                    response(200, json!([scored_note(5, 80, "2026-08-26T00:30:00.000Z")])),
                    response(200, closed),
                    response(200, json!([])),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let gitlab = provider(fake.clone());
        assert_eq!(gitlab.get("7").unwrap().latest_confidence, None);
        assert_eq!(gitlab.get("7").unwrap().latest_confidence, None);
        assert_eq!(fake.requests.lock_or_recover().len(), 4);
    }
}
