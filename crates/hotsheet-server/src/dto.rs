//! Request / response DTOs.

use crate::api_error::{ActorReq, ApiError};
use crate::opt_parse;
use axum::http::StatusCode;
use hotsheet_index::TicketRow;
use hotsheet_model::{Confidence, ConfidenceError, NoteKind, Ulid};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::{ProjectTicketRef, SortKey, TicketQuery};
use serde::{Deserialize, Serialize};
use std::path::Path as FsPath;

// ---- request / response DTOs -----------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ListParams {
    /// Checkout page only: read local git sources without touching external credentials.
    pub(crate) source: Option<String>,
    status: Option<String>,
    /// Built-in multi-status client collection (`queue`, `archive`, `trash`, or `all`).
    collection: Option<String>,
    priority: Option<String>,
    category: Option<String>,
    /// Comma-separated; a ticket must carry all of them.
    tags: Option<String>,
    text: Option<String>,
    up_next: Option<bool>,
    open: Option<bool>,
    /// Filter by close reason (completed|not_planned|duplicate|obsolete|works_as_designed).
    close_reason: Option<String>,
    /// `true` = only closed tickets; `false` = only tickets with no close reason.
    closed: Option<bool>,
    /// Only tickets assigned to this person (git email).
    assignee: Option<String>,
    /// Only tickets with a review request for this person (git email).
    review_requested: Option<String>,
    /// Only tickets whose review was requested by this person (git email).
    review_by: Option<String>,
    /// User-facing Needs Review state (unanswered feedback or an explicit review request).
    needs_review: Option<bool>,
    /// Recorded AI creator (HS2-18QFJ5); unknown provenance does not match.
    ai_created: Option<bool>,
    /// Comma-separated store-evaluable `is:` states; every one must hold (HS2-VGPV7R).
    #[serde(rename = "is")]
    lifecycles: Option<String>,
    /// A Boolean search each ticket source evaluates (HS2-27QCGC). Due and commit terms
    /// require the checkout route. Unsupported terms return `search_expression_unsupported`.
    pub(crate) expr: Option<String>,
    /// `true` = only claimed tickets; `false` = only unclaimed.
    claimed: Option<bool>,
    /// `true` = only blocked tickets; `false` = only unblocked (HS2-T84F9F).
    blocked: Option<bool>,
    /// Only tickets in this group: a group id, or a name matched without regard to case
    /// or spacing (HS2-PDSHNN). A checkout route resolves the name through its registry.
    pub(crate) group: Option<String>,
    /// The ids a checkout's registry resolves `group` to (HS2-9KZSD4); never read from
    /// the request.
    #[serde(skip)]
    pub(crate) group_ids: Vec<String>,
    /// `true` = only grouped tickets; `false` = only ungrouped (HS2-PDSHNN).
    has_group: Option<bool>,
    /// Only tickets linked to this milestone: an id, or a title a checkout route resolves
    /// through its registry (HS2-A820C1).
    pub(crate) milestone: Option<String>,
    /// The ids a checkout's registry resolves `milestone` to; never read from the request.
    #[serde(skip)]
    pub(crate) milestone_ids: Option<Vec<String>>,
    /// `true` = only tickets with a milestone; `false` = only tickets without.
    has_milestone: Option<bool>,
    /// Only tickets whose effective due date is on or before this `YYYY-MM-DD` date.
    pub(crate) due_before: Option<String>,
    /// The checkout's open milestones due by `due_before`; never read from the request.
    #[serde(skip)]
    pub(crate) due_milestone_ids: Vec<String>,
    /// ISO-8601 `created_at` / `updated_at` range bounds (inclusive).
    created_after: Option<String>,
    created_before: Option<String>,
    updated_after: Option<String>,
    updated_before: Option<String>,
    completed_after: Option<String>,
    completed_before: Option<String>,
    verified_after: Option<String>,
    verified_before: Option<String>,
    /// Inclusive bounds on the derived `latest_confidence` (0-100, HS2-RD4M29).
    min_confidence: Option<u8>,
    max_confidence: Option<u8>,
    has_attachment: Option<bool>,
    has_media_annotation: Option<bool>,
    /// Checkout-only filter: whether repository commits reference the ticket slug.
    pub(crate) has_commit: Option<bool>,
    /// Comma-separated attachment filename patterns; `*` is a wildcard.
    attachment: Option<String>,
    sort: Option<String>,
    /// Sort direction for bounded checkout pages (`ascending` or `descending`).
    direction: Option<String>,
    pub(crate) limit: Option<usize>,
    /// Opt into the bounded checkout page envelope. Capped to protect server and browser.
    pub(crate) page_size: Option<usize>,
    /// Opaque checkout-level cursor returned by a prior paged response.
    pub(crate) cursor: Option<String>,
    /// Eight comma-separated RFC 3339 local-day boundaries for exact seven-day summaries.
    pub(crate) summary_days: Option<String>,
    /// Checkout pages only: `counts=false` skips the navigation counts (returned as `null`),
    /// so whole-checkout walkers avoid a provider summary walk per page (HS2-VPEAM4).
    pub(crate) counts: Option<bool>,
    /// Keyset cursor (a ULID): return rows strictly after this one in `sort` order (HS2-TCDTCH).
    page_after: Option<String>,
    /// Omit the Markdown body from each row (default true). `compact=false` keeps it.
    pub(crate) compact: Option<bool>,
    /// Comma-separated field allow-list for a leaner-than-compact projection (HS2-GY3GWT):
    /// each row keeps only these keys (plus `slug`). Empty/absent = the full compact row.
    pub(crate) fields: Option<String>,
}

/// Parse the `fields=` allow-list: names trimmed, empties dropped, and an unknown name
/// refused with 400 naming it (HS2-Q2JEGK).
pub(crate) fn parse_fields(fields: &Option<String>) -> Result<Vec<String>, ApiError> {
    fields
        .as_deref()
        .map(hotsheet_ticketing::wire::parse_field_list)
        .transpose()
        .map(Option::unwrap_or_default)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))
}

/// Serialize compact rows to a JSON array, applying the `fields` projection if any.
pub(crate) fn rows_to_json(rows: Vec<TicketRow>, fields: &[String]) -> serde_json::Value {
    let mut vals: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|r| serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
        .collect();
    hotsheet_ticketing::wire::project_fields(&mut vals, fields);
    serde_json::Value::Array(vals)
}

impl ListParams {
    /// Build the `TicketQuery`, resolving the `me` sentinel in person filters against the
    /// store's git identity (HS2-TCDTCH). `store_root` is the store the query runs against.
    pub(crate) fn into_query(self, store_root: &FsPath) -> Result<TicketQuery, ApiError> {
        self.into_query_scope(store_root, false)
    }

    pub(crate) fn into_checkout_query(self, store_root: &FsPath) -> Result<TicketQuery, ApiError> {
        self.into_query_scope(store_root, true)
    }

    fn into_query_scope(
        self,
        store_root: &FsPath,
        checkout: bool,
    ) -> Result<TicketQuery, ApiError> {
        let sort = match self.sort {
            Some(s) => s
                .parse::<SortKey>()
                .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e))?,
            None => SortKey::default(),
        };
        let descending = match self.direction.as_deref() {
            None | Some("ascending") => false,
            Some("descending") => true,
            Some(other) => {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    format!("invalid direction '{other}'"),
                ));
            }
        };
        // `me` → the store's git user.email; a `me` that can't be resolved is an error, not a
        // silent match-everyone (docs/10 §10.3).
        let resolve_person = |v: Option<String>| -> Result<Option<String>, ApiError> {
            match v {
                None => Ok(None),
                Some(raw) if raw.eq_ignore_ascii_case(hotsheet_ticketing::ME) => {
                    hotsheet_ticketing::current_user_email(store_root)
                        .map(Some)
                        .ok_or_else(|| {
                            ApiError::new(
                                StatusCode::BAD_REQUEST,
                                "cannot resolve 'me': no git user.email configured",
                            )
                        })
                }
                Some(raw) => Ok(Some(raw)),
            }
        };
        let page_after = match self.page_after {
            Some(s) => Some(Ulid::from_string(&s).map_err(|_| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid page_after cursor (not a ULID)",
                )
            })?),
            None => None,
        };
        for (name, bound) in [
            ("min_confidence", self.min_confidence),
            ("max_confidence", self.max_confidence),
        ] {
            if bound.is_some_and(|value| value > Confidence::MAX) {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    format!("{name} must be an integer from 0 to 100"),
                ));
            }
        }
        let due_before = self
            .due_before
            .as_deref()
            .map(hotsheet_model::validate_due_on)
            .transpose()
            .map_err(|error| {
                ApiError::new(StatusCode::BAD_REQUEST, error.to_string()).with_code(error.code())
            })?;
        let milestone_ids = match (self.milestone, self.milestone_ids) {
            (Some(_), Some(ids)) => Some(ids),
            (Some(input), None) => Some(hotsheet_ticketing::milestone_project::filter_ids(
                None, &input,
            )),
            (None, _) => None,
        };
        Ok(TicketQuery {
            group: self.group,
            group_ids: self.group_ids,
            has_group: self.has_group,
            milestone_ids,
            has_milestone: self.has_milestone,
            due_before,
            due_milestone_ids: self.due_milestone_ids,
            status: opt_parse(self.status.as_deref())?,
            collection: opt_parse(self.collection.as_deref())?,
            priority: opt_parse(self.priority.as_deref())?,
            category: self.category,
            tags: self
                .tags
                .map(|t| {
                    t.split(',')
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            text: self.text,
            up_next_only: self.up_next.unwrap_or(false),
            open_only: self.open.unwrap_or(false),
            close_reason: opt_parse(self.close_reason.as_deref())?,
            closed: self.closed,
            assignee: resolve_person(self.assignee)?,
            review_requested: resolve_person(self.review_requested)?,
            review_by: resolve_person(self.review_by)?,
            needs_review: self.needs_review,
            ai_created: self.ai_created,
            lifecycles: self
                .lifecycles
                .as_deref()
                .map(hotsheet_ticketing::parse_lifecycle_list)
                .transpose()
                .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?
                .unwrap_or_default(),
            // `is=active` reads leases at each request's own time (HS2-M9F08J).
            lifecycle_now: None,
            expression: self
                .expr
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                .map(|text| {
                    let parse = if checkout {
                        hotsheet_ticketing::saved_views::checkout_search_expression
                    } else {
                        hotsheet_ticketing::saved_views::search_expression
                    };
                    parse(text, time::OffsetDateTime::now_utc())
                        .map(|expression| (text.trim().to_owned(), expression))
                        .map_err(|error| {
                            ApiError::new(StatusCode::BAD_REQUEST, error)
                                .with_code("search_expression_unsupported")
                        })
                })
                .transpose()?,
            expression_context: None,
            claimed: self.claimed,
            blocked: self.blocked,
            created_after: self.created_after,
            created_before: self.created_before,
            updated_after: self.updated_after,
            updated_before: self.updated_before,
            completed_after: self.completed_after,
            completed_before: self.completed_before,
            verified_after: self.verified_after,
            verified_before: self.verified_before,
            min_confidence: self.min_confidence,
            max_confidence: self.max_confidence,
            has_attachment: self.has_attachment,
            has_media_annotation: self.has_media_annotation,
            attachment_patterns: self
                .attachment
                .map(|values| {
                    values
                        .split(',')
                        .filter(|value| !value.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            sort,
            descending,
            limit: self.limit,
            page_after,
            after_key: None,
        })
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateReq {
    pub(crate) title: String,
    pub(crate) category: Option<String>,
    pub(crate) priority: Option<String>,
    pub(crate) status: Option<String>,
    pub(crate) details: Option<String>,
    pub(crate) tags: Option<Vec<String>>,
    pub(crate) up_next: Option<bool>,
    /// Blocker tickets (slug or ULID), resolved to ULIDs on create.
    pub(crate) blocked_by: Option<Vec<String>>,
    /// Qualified source ticket when this creation is an explicit follow-up.
    pub(crate) follow_up_to: Option<String>,
    /// The group to create the ticket in (HS2-PDSHNN); absent, null, or empty = ungrouped.
    #[serde(default)]
    pub(crate) group: Option<String>,
    /// The route already chose the spelling against its project-wide namespace.
    #[serde(skip)]
    pub(crate) group_resolved: bool,
    /// The milestone to create the ticket in (HS2-A820C1): an id, or on a checkout route a
    /// title its registry names. Absent, null, or empty = none.
    #[serde(default)]
    pub(crate) milestone: Option<String>,
    /// The route already resolved `milestone` to an id through its registry.
    #[serde(skip)]
    pub(crate) milestone_resolved: bool,
    /// The ticket's own due date, `YYYY-MM-DD` (HS2-A820C1).
    #[serde(default)]
    pub(crate) due_on: Option<String>,
    /// Who is creating the ticket (HS2-9FPHWY), recorded as its `created_by`. Absent is
    /// unspecified, never assumed human or AI.
    #[serde(default)]
    pub(crate) actor: Option<ActorReq>,
    /// Whom an AI creator acted for (HS2-BZQ5V6): `human` when a person asked for the
    /// ticket. Only valid with an `ai` actor; refused with `on_behalf_of_requires_ai`.
    #[serde(default)]
    pub(crate) on_behalf_of: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct UpdateReq {
    pub(crate) expected_token: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) details: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) priority: Option<String>,
    pub(crate) status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_patch")]
    pub(crate) started_phase: Option<Option<String>>,
    pub(crate) tags: Option<Vec<String>>,
    pub(crate) up_next: Option<bool>,
    /// Replace the blocker set (slug or ULID); `[]` clears it, absent leaves it.
    pub(crate) blocked_by: Option<Vec<String>>,
    /// Set, clear with JSON null, or leave unchanged when absent.
    #[serde(default, deserialize_with = "deserialize_nullable_patch")]
    pub(crate) blocked_reason: Option<Option<String>>,
    /// Set the group, clear it with JSON null, or leave it unchanged when absent
    /// (HS2-PDSHNN).
    #[serde(default, deserialize_with = "deserialize_nullable_patch")]
    pub(crate) group: Option<Option<String>>,
    /// The route already chose the spelling against its project-wide namespace.
    #[serde(skip)]
    pub(crate) group_resolved: bool,
    /// Set the milestone (an id, or on a checkout route a title), clear it with JSON null,
    /// or leave it unchanged when absent (HS2-A820C1). Not a content edit.
    #[serde(default, deserialize_with = "deserialize_nullable_patch")]
    pub(crate) milestone: Option<Option<String>>,
    /// The route already resolved `milestone` to an id through its registry.
    #[serde(skip)]
    pub(crate) milestone_resolved: bool,
    /// Set the ticket's own due date (`YYYY-MM-DD`), clear it with JSON null, or leave it
    /// unchanged when absent (HS2-A820C1). Not a content edit.
    #[serde(default, deserialize_with = "deserialize_nullable_patch")]
    pub(crate) due_on: Option<Option<String>>,
    /// Optional note to append alongside the field update.
    pub(crate) note: Option<String>,
    /// Rating revision. This is a feedback-only update; repeated ratings from the
    /// same actor and target retain one source note id.
    pub(crate) ai_feedback: Option<AiFeedbackReq>,
    /// Existing note ULID to edit; absent appends a new note.
    pub(crate) note_id: Option<String>,
    /// The human explicitly opened an AI FEEDBACK NEEDED prompt for editing (HS2-ZXGEFE);
    /// without it a human text edit of such a prompt is refused with 409 (HS2-MB2Q10).
    #[serde(default)]
    pub(crate) edit_feedback_prompt: bool,
    /// Explicit appended-note kind, or intentional correction of `note_id`.
    /// Omission preserves legacy inference on append and the current kind on edit.
    pub(crate) note_kind: Option<NoteKind>,
    /// Set, clear with JSON null on an existing note, or leave the timeline headline unchanged.
    #[serde(default, deserialize_with = "deserialize_nullable_patch")]
    pub(crate) note_summary: Option<Option<String>>,
    /// Request note id answered by the appended note, or by the existing note named by
    /// `note_id` (HS2-J4G9GB), where JSON null removes the link. Absent leaves it unchanged.
    #[serde(default, deserialize_with = "deserialize_nullable_patch")]
    pub(crate) response_to: Option<Option<String>>,
    /// Optional AI completion confidence (integer 0-100) on the appended note
    /// (HS2-DWTJ43), or on the note named by `note_id`, where JSON null clears it
    /// (HS2-CY4CWC). Kept as raw JSON so a malformed value gets an explicit 400.
    #[serde(default, deserialize_with = "deserialize_nullable_patch")]
    note_confidence: Option<Option<serde_json::Value>>,
    /// Who is acting (HS2-RD4M29): `{"role":"human|ai|system","id":"..."}`. Absent is
    /// unspecified, never assumed AI.
    #[serde(default)]
    pub(crate) actor: Option<ActorReq>,
    /// Commits holding this ticket's work; an AI completion verifies these are on the
    /// remote instead of searching for slug-first commits (HS2-R8ZH4K).
    #[serde(default)]
    pub(crate) commits: Vec<String>,
    /// The ticket has no code commits: an AI completion skips the remote-commit check and
    /// records the opt-out (HS2-R8ZH4K).
    #[serde(default)]
    pub(crate) no_commit: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct AiFeedbackReq {
    pub(crate) target: String,
    /// Required; JSON null explicitly withdraws the current rating.
    pub(crate) rating: serde_json::Value,
    pub(crate) explanation: Option<String>,
}

impl UpdateReq {
    pub(crate) fn commit_claim(&self) -> hotsheet_ticketing::completion_remote::CommitClaim {
        hotsheet_ticketing::completion_remote::CommitClaim {
            commits: self.commits.clone(),
            no_commit: self.no_commit,
        }
    }

    pub(crate) fn validate_feedback_only(&self) -> Result<(), ApiError> {
        if self.title.is_some()
            || self.details.is_some()
            || self.category.is_some()
            || self.priority.is_some()
            || self.status.is_some()
            || self.started_phase.is_some()
            || self.tags.is_some()
            || self.up_next.is_some()
            || self.blocked_by.is_some()
            || self.blocked_reason.is_some()
            || self.group.is_some()
            || self.milestone.is_some()
            || self.due_on.is_some()
            || self.note.is_some()
            || self.note_id.is_some()
            || self.edit_feedback_prompt
            || self.note_kind.is_some()
            || self.note_summary.is_some()
            || self.response_to.is_some()
            || self.note_confidence.is_some()
        {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "AI feedback must be updated separately from ticket fields and notes",
            ));
        }
        Ok(())
    }

    /// Validate the optional note confidence as a JSON integer from 0 to 100.
    ///
    /// Appending: a score needs a non-empty note, and null means "no score".
    /// Editing (`note_id`): absent leaves the score unchanged, an integer replaces it,
    /// and null clears it; the note text may be omitted.
    pub(crate) fn note_confidence_change(
        &self,
        editing_note: bool,
    ) -> Result<Option<Option<Confidence>>, ApiError> {
        let Some(value) = self.note_confidence.as_ref() else {
            return Ok(None);
        };
        let Some(value) = value else {
            return Ok(editing_note.then_some(None));
        };
        if !editing_note && self.note.as_deref().is_none_or(str::is_empty) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "note_confidence requires a non-empty note",
            ));
        }
        value
            .as_u64()
            .ok_or_else(|| ConfidenceError(value.to_string()))
            .and_then(Confidence::new)
            .map(|confidence| Some(Some(confidence)))
            .map_err(|error| {
                ApiError::new(StatusCode::BAD_REQUEST, format!("note_confidence: {error}"))
            })
    }
}

pub(crate) fn deserialize_nullable_patch<'de, D, T>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// `POST /batch` body: apply the same field update to every listed ticket (HS2-86).
#[derive(Debug, Deserialize)]
pub(crate) struct BatchReq {
    /// Tickets to update (slug or ULID).
    pub(crate) ids: Vec<String>,
    /// The same update applied to each — the `UpdateReq` fields, flattened in.
    #[serde(flatten)]
    pub(crate) update: UpdateReq,
}

/// The per-ticket outcome of a batch update.
#[derive(Debug, Serialize)]
pub(crate) struct BatchResult {
    /// Slugs of the tickets updated.
    pub(crate) updated: Vec<String>,
    /// Tickets that failed, with why (a bad batch never aborts the rest).
    pub(crate) errors: Vec<BatchError>,
}

#[derive(Debug, Serialize)]
pub(crate) struct BatchError {
    pub(crate) id: String,
    pub(crate) message: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CloseReq {
    pub(crate) reason: String,
    pub(crate) duplicate_of: Option<DuplicateOfReq>,
    /// Who is closing (HS2-RD4M29); an `ai` completed-close needs a scored cycle.
    #[serde(default)]
    pub(crate) actor: Option<ActorReq>,
    /// Commits holding this ticket's work; an AI completion verifies these are on the
    /// remote instead of searching for slug-first commits (HS2-R8ZH4K).
    #[serde(default)]
    pub(crate) commits: Vec<String>,
    /// The ticket has no code commits: an AI completion skips the remote-commit check and
    /// records the opt-out (HS2-R8ZH4K).
    #[serde(default)]
    pub(crate) no_commit: bool,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum DuplicateOfReq {
    Legacy(String),
    Qualified(ProjectTicketRef),
}

#[derive(Debug, Deserialize)]
pub(crate) struct ClaimReq {
    pub(crate) worker: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) lease_minutes: Option<i64>,
    /// Estimated completion time: a duration such as `45m` or an RFC 3339 timestamp (HS2-DQQ0AX).
    pub(crate) eta: Option<String>,
    /// Exact claims only: `false` leases the ticket without starting it (HS2-QZVKDV). Absent
    /// or `true` starts a Not Started ticket, as before. Claim-next refuses `false`.
    pub(crate) start: Option<bool>,
    /// Who is claiming (HS2-RD4M29). It attributes the Started and Analyzing activity a
    /// starting claim writes (HS2-0YMSNB); absent leaves that activity unattributed.
    #[serde(default)]
    pub(crate) actor: Option<ActorReq>,
}

impl ClaimReq {
    /// HS2-QZVKDV: claim-next always starts what it selects, so it refuses the opt-out
    /// instead of ignoring it.
    pub(crate) fn require_start(&self) -> Result<(), crate::api_error::ApiError> {
        if self.start == Some(false) {
            return Err(crate::api_error::ApiError::new(
                axum::http::StatusCode::BAD_REQUEST,
                "start: false is only for an exact claim; claim-next always starts the ticket it selects",
            ));
        }
        Ok(())
    }

    /// HS2-0YMSNB: the note authorship of the claiming actor; a malformed actor is a 400.
    pub(crate) fn note_actor(
        &self,
    ) -> Result<Option<hotsheet_model::NoteActor>, crate::api_error::ApiError> {
        Ok(hotsheet_ticketing::actor::note_actor(
            crate::api_error::parse_actor(self.actor.as_ref())?.as_ref(),
        ))
    }
}

/// `POST /claim-next` bodies: a [`ClaimReq`] plus the human-assignment scope
/// (HS2-NHEJ10, docs/10 §10.4). Exact claims take no scope.
#[derive(Debug, Deserialize)]
pub(crate) struct ClaimNextReq {
    #[serde(flatten)]
    pub(crate) claim: ClaimReq,
    /// Only tickets assigned to this person; `me` is the store's git `user.email`.
    pub(crate) assignee: Option<String>,
    /// Only tickets with no assignee.
    #[serde(default)]
    pub(crate) unassigned: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ReleaseReq {
    pub(crate) worker: Option<String>,
    pub(crate) force: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RenewReq {
    pub(crate) worker: Option<String>,
    pub(crate) lease_minutes: Option<i64>,
    /// A new estimated completion time; omitted keeps the current one (HS2-DQQ0AX).
    pub(crate) eta: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WsParams {
    pub(crate) secret: Option<SecretString>,
}

// The full-ticket + note wire DTOs (`ApiTicket`/`ApiNote`) and their `From<&Ticket>`
// mapping live in `hotsheet_ticketing::wire` and are re-exported at the top of this
// module — one definition, shared with the MCP shim (wire SSOT, `docs/04` §4.2).

#[cfg(test)]
mod hs2_9zmc7n_tests {
    use super::WsParams;
    use axum::extract::Query;
    use axum::http::Uri;

    /// HS2-9ZMC7N: the WebSocket query secret decodes exactly as the plain string did and
    /// never appears in `Debug`.
    #[test]
    fn hs2_9zmc7n_ws_params_secret_decodes_and_is_redacted() {
        let uri: Uri = "/ws?secret=synthetic%20secret".parse().unwrap();
        let Query(params) = Query::<WsParams>::try_from_uri(&uri).unwrap();
        assert_eq!(
            params.secret.as_ref().map(|s| s.expose()),
            Some("synthetic secret")
        );
        let printed = format!("{params:?} {params:#?}");
        assert!(!printed.contains("synthetic"), "{printed}");
        assert!(printed.contains("Some(<redacted>)"), "{printed}");

        let uri: Uri = "/ws".parse().unwrap();
        let Query(params) = Query::<WsParams>::try_from_uri(&uri).unwrap();
        assert!(params.secret.is_none());
    }
}
