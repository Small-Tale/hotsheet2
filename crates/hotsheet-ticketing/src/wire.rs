//! Wire DTOs — the **single** definition of a ticket's JSON shape, shared across
//! every surface (server REST/WS, the MCP shim's HTTP *and* direct-core backends),
//! so no surface re-derives it and the shapes can't drift (`docs/04` §4.2, wire
//! SSOT). `From<&Ticket>` is the one mapping from the domain model to the wire.
//!
//! Two shapes:
//! - [`ApiTicket`] — the full ticket (frontmatter + Markdown body + notes), returned
//!   by get/create/update/close.
//! - [`TicketRow`] — the compact list row (no notes), returned by a query. The index
//!   builds the same struct from its SQL columns, and a serverless scan builds it via
//!   [`TicketRow::from`], so a list looks identical whichever path produced it.

use hotsheet_model::{
    ClaimEvent, CloseReason, Confidence, NoteKind, Priority, ReviewRequest, Status, Ticket,
    Timestamp,
};
use serde::{Deserialize, Serialize};

use crate::auto_context::{self, AutoContextEntry, TicketAutoContext};

/// The full ticket on the wire (unlike the frontmatter-only serde on [`Ticket`],
/// this carries the Markdown body and the notes).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiTicket {
    /// Project-scoped provider connection that owns this ticket.
    pub connection_id: String,
    /// Provider-native id (ULID for the default git provider).
    pub native_id: String,
    /// Unambiguous identity across every connected ticket system.
    pub qualified_id: String,
    /// Native browser URL when the provider has one.
    pub native_url: Option<String>,
    /// Provider-native optimistic-concurrency token (opaque to callers).
    pub concurrency_token: Option<String>,
    /// Provisional local writes that have not been acknowledged by the provider.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_operation_ids: Vec<String>,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub details: String,
    pub category: String,
    pub priority: Priority,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_phase: Option<hotsheet_model::StartedPhase>,
    pub up_next: bool,
    /// Computed review state carried on full responses as well as compact rows so
    /// selecting a ticket cannot discard the list's needs-review presentation.
    pub feedback_needed: bool,
    /// User-facing review state, including explicit review requests.
    #[serde(default)]
    pub needs_review: bool,
    pub tags: Vec<String>,
    pub blocked_by: Vec<String>,
    /// Explicit follow-up targets, including project and provider identity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<hotsheet_model::ProjectTicketRef>,
    /// Links to tickets in declared orchestration targets (HS2-AZ15GA).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orchestration_links: Vec<hotsheet_model::OrchestrationLink>,
    /// Creation succeeded, but the requested source link still needs an idempotent repair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up_link_error: Option<String>,
    pub blocked_reason: Option<String>,
    /// The ticket's group display name (HS2-PDSHNN); null when ungrouped or when the
    /// provider has no `groups` capability.
    #[serde(default)]
    pub group: Option<String>,
    /// The ticket's milestone id (HS2-A820C1); omitted when unlinked or when the provider
    /// has no `milestones` capability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    /// The ticket's own due date, `YYYY-MM-DD` (HS2-A820C1); omitted when unset or when the
    /// provider has no `due_dates` capability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    pub created_at: String,
    /// Who created the ticket (HS2-9FPHWY): `{"role":"human|ai|system","id":...}`. Omitted
    /// when unknown (older tickets, unspecified callers, and external providers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<hotsheet_model::NoteActor>,
    pub updated_at: String,
    pub completed_at: Option<String>,
    pub verified_at: Option<String>,
    pub closed_at: Option<String>,
    pub close_reason: Option<CloseReason>,
    pub duplicate_of: Option<String>,
    /// Provenance of a cross-store copy: the source ticket's ULID (HS2-60).
    pub copied_from: Option<String>,
    pub transfer_operation_id: Option<String>,
    pub transferred_from: Option<String>,
    /// A `moved` tombstone's redirect: the destination store this ULID now lives in (HS2-60).
    pub moved_to_store: Option<String>,
    /// When the move happened (tombstones only).
    pub moved_at: Option<String>,
    pub claimed_by: Option<String>,
    pub claim_lease_expires_at: Option<String>,
    /// The live claim holder's estimated completion time (HS2-DQQ0AX).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_eta_at: Option<String>,
    /// When the live claim began, derived from `claim_history` (HS2-XQMDQB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_started_at: Option<String>,
    /// When the current Started phase began, derived from phase activity notes (HS2-YDGM04).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_phase_since: Option<String>,
    /// Typical (median) duration of the current Started phase in this store, in
    /// milliseconds; present only with at least three prior closed spans (HS2-9AP3M3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_phase_estimate_ms: Option<u64>,
    pub worker_label: Option<String>,
    /// Whether a live claim's worker belongs to this Hot Sheet host or to a separate one seen
    /// through the synced store (HS2-DQJPW0); absent without a claim or for a claim written
    /// before hosts were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_origin: Option<crate::claim_host::ClaimOrigin>,
    /// HS2-ZR8B4N: how this machine's ticket store sees the claim beside the frontmatter,
    /// from its claim backend (`docs/36` §36.14): `provisional` while the live claim was
    /// taken offline and is not confirmed (advisory, never exclusive), or `lost` while a
    /// claim this host held was given to another machine and the losing session has not
    /// been told yet. Absent otherwise and for every store without a bound claim backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_standing: Option<crate::claim_gate::ClaimStanding>,
    /// The ticket's original Hot Sheet 1 number (e.g. `HS-1234`) when imported (HS2-XB5R3Y).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_number: Option<String>,
    pub claim_count: u32,
    /// Append-only lease lifecycle used to derive exact active intervals. A missing
    /// release is bounded by the last claim/renew event's lease expiry.
    pub claim_history: Vec<ClaimEvent>,
    pub assignees: Vec<String>,
    pub review_requests: Vec<ReviewRequest>,
    pub schema: u32,
    pub notes: Vec<ApiNote>,
    /// Derived completion confidence of a `completed`/`verified` ticket: the newest
    /// scored note of the current completion cycle (`ops::latest_confidence`,
    /// HS2-DWTJ43). Never persisted; absent when the ticket has no current score.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_confidence: Option<u8>,
    pub attachments: Vec<ApiAttachment>,
    /// Non-fatal, mutation-specific feedback for the caller. Never persisted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Computed standing guidance; never persisted in the ticket file.
    pub auto_context: Vec<TicketAutoContext>,
}

/// One note entry on the wire.
fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiNote {
    pub id: String,
    /// Generated idempotency marker; may differ from a provider-native comment id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotsheet_note_id: Option<String>,
    pub kind: NoteKind,
    /// Explicit author kind intent, preserved by copy and import.
    #[serde(default, skip_serializing_if = "is_false")]
    pub kind_explicit: bool,
    pub created_at: String,
    pub edited_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The author's completion confidence (0-100) recorded on this note (HS2-DWTJ43).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<u8>,
    /// Source note id for AI thumbs feedback; absent on older or unrelated notes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback_for: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub feedback_request: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_to: Option<String>,
    /// Current structured rating, including exact legacy prose ratings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai_feedback: Option<hotsheet_model::AiFeedback>,
    /// True after a human text edit of AI-authored content; false for older notes.
    pub human_edited: bool,
    /// Who wrote the note (HS2-32QDZ3): `{"role":"human|ai|system","id":...}`. Omitted
    /// when unknown, so older clients see an unchanged shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<hotsheet_model::NoteActor>,
    pub text: String,
}

/// Provider-neutral review state for external trackers whose notes are native comments.
///
/// Mirrors [`hotsheet_model::Ticket::feedback_needed`] over already-inferred note kinds:
/// the `details` marker decides only while no note takes part in a feedback exchange
/// (HS2-NVD36W).
pub fn api_feedback_needed(notes: &[ApiNote], details: &str) -> bool {
    if notes.iter().any(|request| {
        request.kind == NoteKind::FeedbackNeeded
            && request.feedback_request
            && !notes
                .iter()
                .any(|reply| reply.response_to.as_deref() == Some(&request.id))
    }) {
        return true;
    }
    notes
        .iter()
        .filter(|note| {
            matches!(note.kind, NoteKind::Regular | NoteKind::FeedbackNeeded)
                && !note.feedback_request
                && note.response_to.is_none()
                && note.ai_feedback.is_none()
                && note.feedback_for.is_none()
        })
        .max_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then(left.id.cmp(&right.id))
        })
        .map_or_else(
            || {
                !notes.iter().any(api_note_participates_in_feedback_exchange)
                    && hotsheet_model::Note::details_request_feedback(details)
            },
            |note| {
                note.kind == NoteKind::FeedbackNeeded
                    && !notes
                        .iter()
                        .any(|reply| reply.response_to.as_deref() == Some(note.id.as_str()))
            },
        )
}

/// `ops::note_feedback_marker_warning` for a wire note after a provider edit (HS2-C1CFSH,
/// HS2-4ZC8VT),
/// matching the provider-native id or the preserved Hot Sheet note id.
pub fn api_note_feedback_marker_warning(ticket: &ApiTicket, note_id: &str) -> Vec<String> {
    let Some(note) = ticket
        .notes
        .iter()
        .find(|note| note.id == note_id || note.hotsheet_note_id.as_deref() == Some(note_id))
    else {
        return Vec::new();
    };
    crate::ops::note_feedback_warnings(
        note.kind,
        note.kind_explicit,
        note.response_to.is_some(),
        crate::ops::note_actor_is_ai(note.actor.as_ref()),
        &note.text,
    )
}

/// [`hotsheet_model::Note::participates_in_feedback_exchange`] for a wire note.
fn api_note_participates_in_feedback_exchange(note: &ApiNote) -> bool {
    matches!(note.kind, NoteKind::Regular | NoteKind::FeedbackNeeded)
        && note.ai_feedback.is_none()
        && note.feedback_for.is_none()
        && !hotsheet_model::Note::text_is_ai_thumbs_feedback(&note.text)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiAttachment {
    pub id: String,
    pub filename: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<hotsheet_model::AttachmentActor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<hotsheet_model::AttachmentPurpose>,
    pub annotations: Vec<hotsheet_model::MediaAnnotation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<hotsheet_model::ImageCrop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

impl From<&Ticket> for ApiTicket {
    fn from(t: &Ticket) -> Self {
        Self::from_provider(t, "git", None)
    }
}

impl ApiTicket {
    pub fn from_provider(t: &Ticket, connection_id: &str, native_url: Option<String>) -> Self {
        let ts = |o: &Option<Timestamp>| o.as_ref().map(|x| x.as_str().to_string());
        let native_id = t.id.to_string();
        ApiTicket {
            connection_id: connection_id.to_string(),
            native_id: native_id.clone(),
            qualified_id: format!("{connection_id}:{native_id}"),
            native_url,
            concurrency_token: Some(t.updated_at.as_str().to_string()),
            pending_operation_ids: Vec::new(),
            id: native_id,
            slug: t.slug.clone(),
            title: t.title.clone(),
            details: t.details.clone(),
            category: t.category.clone(),
            priority: t.priority,
            status: t.status,
            started_phase: t.started_phase,
            up_next: t.up_next,
            feedback_needed: t.feedback_needed(),
            needs_review: t.feedback_needed() || !t.review_requests.is_empty(),
            tags: t.tags.clone(),
            blocked_by: t.blocked_by.iter().map(|u| u.to_string()).collect(),
            follow_ups: t.follow_ups.clone(),
            orchestration_links: t.orchestration_links.clone(),
            follow_up_link_error: None,
            blocked_reason: t.blocked_reason.clone(),
            group: t.group.clone(),
            milestone: t.milestone.clone(),
            due_on: t.due_on.clone(),
            created_at: t.created_at.as_str().to_string(),
            created_by: t.created_by.clone(),
            updated_at: t.updated_at.as_str().to_string(),
            completed_at: ts(&t.completed_at),
            verified_at: ts(&t.verified_at),
            closed_at: ts(&t.closed_at),
            close_reason: t.close_reason,
            duplicate_of: t.duplicate_of.clone(),
            copied_from: t.copied_from.map(|u| u.to_string()),
            transfer_operation_id: t.transfer_operation_id.clone(),
            transferred_from: t.transferred_from.clone(),
            moved_to_store: t.moved_to_store.clone(),
            moved_at: ts(&t.moved_at),
            claimed_by: t.claimed_by.clone(),
            claim_lease_expires_at: ts(&t.claim_lease_expires_at),
            claim_eta_at: ts(&t.claim_eta_at),
            claim_started_at: crate::ops::claim_started_at(t).map(|at| at.as_str().to_string()),
            started_phase_since: crate::phase_timing::started_phase_since(t)
                .map(|at| at.as_str().to_string()),
            started_phase_estimate_ms: None,
            worker_label: t.worker_label.clone(),
            claim_origin: crate::claim_host::claim_origin(
                t,
                crate::claim_host::local_host_id().as_deref(),
            ),
            claim_standing: None,
            legacy_number: t.legacy_number.clone(),
            claim_count: t.claim_count,
            claim_history: t.claim_history.clone(),
            assignees: t.assignees.clone(),
            review_requests: t.review_requests.clone(),
            schema: t.schema,
            notes: t
                .notes
                .iter()
                .map(|n| ApiNote {
                    id: n.id.to_string(),
                    hotsheet_note_id: Some(n.id.to_string()),
                    kind: if n.is_feedback_needed_request() {
                        NoteKind::FeedbackNeeded
                    } else {
                        n.kind
                    },
                    created_at: n.created_at.as_str().to_string(),
                    edited_at: n.edited_at.as_str().to_string(),
                    summary: n.summary.clone(),
                    confidence: n.confidence.map(Confidence::get),
                    feedback_for: n.ai_feedback_for_note().map(|id| id.to_string()),
                    kind_explicit: n.kind_explicit,
                    feedback_request: n.feedback_request,
                    response_to: n.response_to.map(|id| id.to_string()),
                    ai_feedback: n.ai_feedback_value(),
                    human_edited: n.human_edited,
                    actor: n.actor.clone(),
                    text: n.text.clone(),
                })
                .collect(),
            latest_confidence: crate::ops::latest_confidence(t).map(Confidence::get),
            attachments: t
                .attachments
                .iter()
                .map(|attachment| ApiAttachment {
                    id: attachment.id.to_string(),
                    filename: attachment.filename.clone(),
                    created_at: attachment.created_at.as_str().to_string(),
                    batch_id: attachment.batch_id.clone(),
                    batch_label: attachment.batch_label.clone(),
                    actor: attachment.actor.clone(),
                    purpose: attachment.purpose,
                    annotations: attachment.annotations.clone(),
                    crop: attachment.crop,
                    revision: None,
                })
                .collect(),
            warnings: Vec::new(),
            auto_context: Vec::new(),
        }
    }

    pub fn with_auto_context(ticket: &Ticket, entries: &[AutoContextEntry]) -> Self {
        let mut wire = Self::from(ticket);
        wire.auto_context = auto_context::resolve(ticket, entries);
        wire
    }

    pub fn with_provider_auto_context(
        ticket: &Ticket,
        connection_id: &str,
        native_url: Option<String>,
        entries: &[AutoContextEntry],
    ) -> Self {
        let mut wire = Self::from_provider(ticket, connection_id, native_url);
        wire.auto_context = auto_context::resolve(ticket, entries);
        wire
    }
}

/// A query result row — enough to draw a list without touching disk. Notes aren't
/// carried (search hits them via FTS; the file is authoritative). Enum fields are the
/// wire string (e.g. `"high"`, `"not_started"`) so the index's SQL rows and a
/// serverless scan agree byte-for-byte.
///
/// The Markdown `details` body is the one large field, so a **compact** list omits it
/// ([`TicketRow::compact`] blanks it and it's skipped when empty). Ask for the body
/// per-ticket via get, or with a non-compact list.
#[derive(Debug, Clone, Serialize)]
pub struct TicketRow {
    pub connection_id: String,
    pub native_id: String,
    pub qualified_id: String,
    /// A hosted-provider row's provisional local writes the provider has not yet
    /// acknowledged (the list's pending-sync badge, HS2-J4G2WA). Always empty, and so
    /// omitted, for Git rows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_operation_ids: Vec<String>,
    pub id: String,
    pub slug: String,
    pub title: String,
    /// The Markdown body. Omitted from the wire when empty (a compact list clears it).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub details: String,
    pub category: Option<String>,
    pub priority: Option<String>,
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_phase: Option<String>,
    pub up_next: bool,
    /// True when the latest regular/feedback exchange ends in `feedback_needed` — it is
    /// waiting on the user. A later regular note clears the state. Computed here (a
    /// compact row has no notes) so lists need not load every ticket's notes.
    pub feedback_needed: bool,
    /// User-facing review state, including explicit review requests.
    #[serde(default)]
    pub needs_review: bool,
    pub tags: Vec<String>,
    pub blocked_by: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    /// The ticket's group display name (HS2-PDSHNN); omitted when ungrouped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The ticket's milestone id (HS2-A820C1); omitted when unlinked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    /// The ticket's own due date (HS2-A820C1); omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    pub created_at: Option<String>,
    /// Who created the ticket (HS2-9FPHWY); omitted when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<hotsheet_model::NoteActor>,
    pub updated_at: Option<String>,
    pub completed_at: Option<String>,
    pub verified_at: Option<String>,
    pub closed_at: Option<String>,
    pub close_reason: Option<String>,
    pub duplicate_of: Option<String>,
    pub claimed_by: Option<String>,
    pub claim_lease_expires_at: Option<String>,
    /// The live claim holder's estimated completion time (HS2-DQQ0AX).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_eta_at: Option<String>,
    /// When the live claim began, derived from `claim_history` (HS2-XQMDQB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_started_at: Option<String>,
    /// When the current Started phase began, derived from phase activity notes (HS2-YDGM04).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_phase_since: Option<String>,
    /// Typical (median) duration of the current testing phase in this store, in
    /// milliseconds; present only with at least three prior closed spans (HS2-YDGM04).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_phase_estimate_ms: Option<u64>,
    pub worker_label: Option<String>,
    /// [`ApiTicket::claim_origin`] for the row (HS2-DQJPW0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_origin: Option<crate::claim_host::ClaimOrigin>,
    /// [`ApiTicket::claim_standing`] for the row (HS2-ZR8B4N).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_standing: Option<crate::claim_gate::ClaimStanding>,
    /// The ticket's original Hot Sheet 1 number (e.g. `HS-1234`) when it was imported,
    /// so clients can recognize and resolve legacy references in ticket text without an
    /// extra lookup (HS2-XB5R3Y). Absent for tickets that were not imported from HS1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_number: Option<String>,
    pub claim_count: u32,
    /// Derived completion confidence of a completed/verified ticket (HS2-RD4M29), the same
    /// value as the full ticket's `latest_confidence`. Omitted when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_confidence: Option<u8>,
    /// Computed standing guidance; never persisted in the index or ticket file.
    pub auto_context: Vec<TicketAutoContext>,
}

impl From<&Ticket> for TicketRow {
    fn from(t: &Ticket) -> Self {
        let ts = |o: &Option<Timestamp>| o.as_ref().map(|x| x.as_str().to_string());
        TicketRow {
            connection_id: "git".into(),
            native_id: t.id.to_string(),
            qualified_id: format!("git:{}", t.id),
            pending_operation_ids: Vec::new(),
            id: t.id.to_string(),
            slug: t.slug.clone(),
            title: t.title.clone(),
            details: t.details.clone(),
            category: Some(t.category.clone()),
            priority: Some(enum_str(&t.priority)),
            status: Some(enum_str(&t.status)),
            started_phase: t.started_phase.as_ref().map(enum_str),
            up_next: t.up_next,
            feedback_needed: t.feedback_needed(),
            needs_review: t.feedback_needed() || !t.review_requests.is_empty(),
            tags: t.tags.clone(),
            blocked_by: t.blocked_by.iter().map(|u| u.to_string()).collect(),
            blocked_reason: t.blocked_reason.clone(),
            group: t.group.clone(),
            milestone: t.milestone.clone(),
            due_on: t.due_on.clone(),
            created_at: Some(t.created_at.as_str().to_string()),
            created_by: t.created_by.clone(),
            updated_at: Some(t.updated_at.as_str().to_string()),
            completed_at: ts(&t.completed_at),
            verified_at: ts(&t.verified_at),
            closed_at: ts(&t.closed_at),
            close_reason: t.close_reason.as_ref().map(enum_str),
            duplicate_of: t.duplicate_of.clone(),
            claimed_by: t.claimed_by.clone(),
            claim_lease_expires_at: ts(&t.claim_lease_expires_at),
            claim_eta_at: ts(&t.claim_eta_at),
            claim_started_at: crate::ops::claim_started_at(t).map(|at| at.as_str().to_string()),
            started_phase_since: crate::phase_timing::started_phase_since(t)
                .map(|at| at.as_str().to_string()),
            started_phase_estimate_ms: None,
            worker_label: t.worker_label.clone(),
            claim_origin: crate::claim_host::claim_origin(
                t,
                crate::claim_host::local_host_id().as_deref(),
            ),
            claim_standing: None,
            legacy_number: t.legacy_number.clone(),
            claim_count: t.claim_count,
            latest_confidence: crate::ops::latest_confidence(t).map(Confidence::get),
            auto_context: Vec::new(),
        }
    }
}

/// A provider ticket as the shared list row (HS2-DXD7DZ), so a compact provider list has
/// the same keys as a compact store list: no notes, attachments or claim history. The
/// provider's own qualified identity is kept as-is.
impl From<&ApiTicket> for TicketRow {
    fn from(t: &ApiTicket) -> Self {
        TicketRow {
            connection_id: t.connection_id.clone(),
            native_id: t.native_id.clone(),
            qualified_id: t.qualified_id.clone(),
            pending_operation_ids: t.pending_operation_ids.clone(),
            id: t.id.clone(),
            slug: t.slug.clone(),
            title: t.title.clone(),
            details: t.details.clone(),
            category: Some(t.category.clone()),
            priority: Some(enum_str(&t.priority)),
            status: Some(enum_str(&t.status)),
            started_phase: t.started_phase.as_ref().map(enum_str),
            up_next: t.up_next,
            feedback_needed: t.feedback_needed,
            needs_review: t.needs_review,
            tags: t.tags.clone(),
            blocked_by: t.blocked_by.clone(),
            blocked_reason: t.blocked_reason.clone(),
            group: t.group.clone(),
            milestone: t.milestone.clone(),
            due_on: t.due_on.clone(),
            created_at: Some(t.created_at.clone()),
            created_by: t.created_by.clone(),
            updated_at: Some(t.updated_at.clone()),
            completed_at: t.completed_at.clone(),
            verified_at: t.verified_at.clone(),
            closed_at: t.closed_at.clone(),
            close_reason: t.close_reason.as_ref().map(enum_str),
            duplicate_of: t.duplicate_of.clone(),
            claimed_by: t.claimed_by.clone(),
            claim_lease_expires_at: t.claim_lease_expires_at.clone(),
            claim_eta_at: t.claim_eta_at.clone(),
            claim_started_at: t.claim_started_at.clone(),
            started_phase_since: t.started_phase_since.clone(),
            started_phase_estimate_ms: t.started_phase_estimate_ms,
            worker_label: t.worker_label.clone(),
            claim_origin: t.claim_origin,
            claim_standing: t.claim_standing.clone(),
            legacy_number: t.legacy_number.clone(),
            claim_count: t.claim_count,
            latest_confidence: t.latest_confidence,
            auto_context: t.auto_context.clone(),
        }
    }
}

/// A provider list response (HS2-DXD7DZ): full tickets by default, the shared compact row
/// when `compact` is requested, then the optional `fields` allow-list over that shape.
pub fn provider_list_rows(
    tickets: &[ApiTicket],
    compact: bool,
    fields: &[String],
) -> Vec<serde_json::Value> {
    let mut rows: Vec<serde_json::Value> = tickets
        .iter()
        .map(|ticket| {
            if compact {
                serde_json::to_value(TicketRow::compact_from_api(ticket))
            } else {
                serde_json::to_value(ticket)
            }
            .unwrap_or(serde_json::Value::Null)
        })
        .collect();
    project_fields(&mut rows, fields);
    rows
}

impl TicketRow {
    /// [`TicketRow::compact`] for a provider ticket (HS2-DXD7DZ).
    pub fn compact_from_api(t: &ApiTicket) -> Self {
        let mut row = TicketRow::from(t);
        row.details.clear();
        row
    }

    pub fn set_connection(&mut self, connection_id: &str) {
        self.connection_id = connection_id.to_string();
        self.native_id.clone_from(&self.id);
        self.qualified_id = format!("{connection_id}:{}", self.native_id);
    }

    /// A list row without the Markdown `details` body — the compact projection used
    /// for browsing (the body is the one large field; fetch it per-ticket via get).
    pub fn compact(t: &Ticket) -> Self {
        let mut row = TicketRow::from(t);
        row.details.clear();
        row
    }

    /// Drop the `details` body from this row in place (compact an already-built row,
    /// e.g. one produced by the index's SQL).
    pub fn make_compact(&mut self) {
        self.details.clear();
    }

    pub fn add_auto_context(&mut self, entries: &[AutoContextEntry]) {
        self.auto_context = auto_context::resolve_fields(
            self.category.as_deref().unwrap_or_default(),
            &self.tags,
            entries,
        );
    }
}

/// Every name a `fields=` projection can keep: the serialized keys of [`TicketRow`]
/// (index rows) and [`ApiTicket`] (provider rows). A source test pins this list to both
/// struct definitions so a new field is never refused (HS2-Q2JEGK).
pub const PROJECTABLE_FIELDS: &[&str] = &[
    "assignees",
    "attachments",
    "auto_context",
    "blocked_by",
    "blocked_reason",
    "category",
    "claim_count",
    "claim_eta_at",
    "claim_history",
    "claim_lease_expires_at",
    "claim_origin",
    "claim_standing",
    "claim_started_at",
    "claimed_by",
    "close_reason",
    "closed_at",
    "completed_at",
    "concurrency_token",
    "connection_id",
    "copied_from",
    "created_at",
    "created_by",
    "details",
    "due_on",
    "duplicate_of",
    "feedback_needed",
    "follow_up_link_error",
    "follow_ups",
    "group",
    "id",
    "latest_confidence",
    "legacy_number",
    "milestone",
    "moved_at",
    "moved_to_store",
    "native_id",
    "native_url",
    "needs_review",
    "notes",
    "orchestration_links",
    "pending_operation_ids",
    "priority",
    "qualified_id",
    "review_requests",
    "schema",
    "slug",
    "started_phase",
    "started_phase_estimate_ms",
    "started_phase_since",
    "status",
    "tags",
    "title",
    "transfer_operation_id",
    "transferred_from",
    "up_next",
    "updated_at",
    "verified_at",
    "warnings",
    "worker_label",
];

/// The names a ticket row projection does not recognize.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "unknown fields: {} (fields must name ticket row keys such as slug, title, status)",
    .names.join(", ")
)]
pub struct UnknownTicketFields {
    /// Unknown names in request order, including repeats.
    pub names: Vec<String>,
}

/// Parse a `fields=` allow-list: comma-separated, each name trimmed, empty entries
/// dropped. A name outside [`PROJECTABLE_FIELDS`] is refused with a message naming every
/// unknown key, instead of being silently dropped (HS2-Q2JEGK).
pub fn parse_field_list(raw: &str) -> Result<Vec<String>, UnknownTicketFields> {
    let (fields, unknown): (Vec<_>, Vec<_>) = raw
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .partition(|name| PROJECTABLE_FIELDS.contains(&name.as_str()));
    if unknown.is_empty() {
        Ok(fields)
    } else {
        Err(UnknownTicketFields { names: unknown })
    }
}

/// A leaner-than-compact list projection (HS2-GY3GWT item 1): keep only `fields` on each
/// row object, for a truly minimal browse row (e.g. `slug,status,up_next,title`) without
/// changing the shared [`TicketRow`] wire shape. Operates on already-serialized rows so the
/// server and MCP share one implementation. Rules:
/// - `slug` is **always** kept, so a projected row is still identifiable even if the caller
///   forgot to ask for it.
/// - Unknown field names are ignored here; [`parse_field_list`] refuses them at the
///   request boundary. A non-object element is left untouched.
/// - An empty `fields` list is a no-op (returns the full rows).
pub fn project_fields(rows: &mut [serde_json::Value], fields: &[String]) {
    use std::collections::HashSet;
    if fields.is_empty() {
        return;
    }
    let keep: HashSet<&str> = fields
        .iter()
        .map(String::as_str)
        .chain(std::iter::once("slug"))
        .collect();
    for row in rows.iter_mut() {
        if let Some(obj) = row.as_object_mut() {
            obj.retain(|k, _| keep.contains(k.as_str()));
        }
    }
}

/// The wire string of a serde-string enum (`"high"`, `"not_started"`, …) — the same
/// form the index stores, so rows match regardless of how they were built.
fn enum_str<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|x| x.as_str().map(String::from))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_model::{Attachment, MediaAnnotation, Ticket, Ulid, derive_slug};

    fn ticket() -> Ticket {
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let now = Timestamp::new("2026-08-20T00:00:00Z");
        let mut t = Ticket::new(
            id,
            derive_slug(&id, "HS"),
            "Fix flicker",
            "bug",
            now.clone(),
            now,
        );
        t.priority = Priority::High;
        t.status = Status::Started;
        t.up_next = true;
        t
    }

    #[test]
    fn row_enum_fields_are_wire_strings() {
        let mut ticket = ticket();
        ticket.claimed_by = Some("codex-1".into());
        ticket.claim_lease_expires_at = Some(Timestamp::new("2026-08-20T00:30:00Z"));
        let row = TicketRow::from(&ticket);
        assert_eq!(row.priority.as_deref(), Some("high"));
        assert_eq!(row.status.as_deref(), Some("started"));
        assert_eq!(row.category.as_deref(), Some("bug"));
        assert!(row.up_next);
        assert!(row.slug.starts_with("HS-"));
        assert_eq!(row.claimed_by.as_deref(), Some("codex-1"));
        assert_eq!(
            row.claim_lease_expires_at.as_deref(),
            Some("2026-08-20T00:30:00Z")
        );
    }

    #[test]
    fn legacy_number_round_trips_on_row_and_full_wire_and_is_omitted_when_absent() {
        // Absent by default → dropped from both wire shapes' JSON.
        let plain = ticket();
        assert_eq!(TicketRow::from(&plain).legacy_number, None);
        assert_eq!(ApiTicket::from(&plain).legacy_number, None);
        let row_json = serde_json::to_value(TicketRow::from(&plain)).unwrap();
        assert!(row_json.get("legacy_number").is_none());
        let full_json = serde_json::to_value(ApiTicket::from(&plain)).unwrap();
        assert!(full_json.get("legacy_number").is_none());

        // A retained HS1 number is carried on the row, the compact row, and the full ticket.
        let mut imported = ticket();
        imported.legacy_number = Some("HS-1234".into());
        assert_eq!(
            TicketRow::from(&imported).legacy_number.as_deref(),
            Some("HS-1234")
        );
        assert_eq!(
            TicketRow::compact(&imported).legacy_number.as_deref(),
            Some("HS-1234")
        );
        assert_eq!(
            ApiTicket::from(&imported).legacy_number.as_deref(),
            Some("HS-1234")
        );
        assert_eq!(
            serde_json::to_value(TicketRow::from(&imported)).unwrap()["legacy_number"],
            "HS-1234"
        );
        assert_eq!(
            serde_json::to_value(ApiTicket::from(&imported)).unwrap()["legacy_number"],
            "HS-1234"
        );
    }

    #[test]
    fn hs2_9fphwy_creator_is_on_every_wire_shape_and_omitted_when_unknown() {
        let plain = ticket();
        for json in [
            serde_json::to_value(TicketRow::from(&plain)).unwrap(),
            serde_json::to_value(ApiTicket::from(&plain)).unwrap(),
        ] {
            assert!(json.get("created_by").is_none());
        }

        let mut filed = ticket();
        filed.created_by = Some(hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("codex-1".into()),
            on_behalf_of: None,
        });
        let expected = serde_json::json!({ "role": "ai", "id": "codex-1" });
        let api = ApiTicket::from(&filed);
        for json in [
            serde_json::to_value(TicketRow::from(&filed)).unwrap(),
            serde_json::to_value(TicketRow::compact(&filed)).unwrap(),
            serde_json::to_value(&api).unwrap(),
            serde_json::to_value(TicketRow::compact_from_api(&api)).unwrap(),
        ] {
            assert_eq!(json["created_by"], expected);
        }
        let projected = provider_list_rows(
            std::slice::from_ref(&api),
            true,
            &["slug".into(), "created_by".into()],
        );
        assert_eq!(projected[0]["created_by"], expected);
    }

    #[test]
    fn feedback_needed_row_flag_tracks_a_feedback_needed_note() {
        use hotsheet_model::Note;
        let note = |id, kind, created_at| Note {
            id: Ulid::from_string(id).unwrap(),
            kind,
            created_at: Timestamp::new(created_at),
            edited_at: Timestamp::new(created_at),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "please confirm".into(),
        };

        // No notes → not waiting on the user.
        assert!(!TicketRow::from(&ticket()).feedback_needed);

        // A regular note alone doesn't raise the flag.
        let mut regular = ticket();
        regular.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FB1",
            NoteKind::Regular,
            "2026-08-20T00:00:00Z",
        ));
        assert!(!TicketRow::from(&regular).feedback_needed);

        // A feedback_needed note does — including on the compact list row and its JSON.
        let mut waiting = ticket();
        waiting.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FB1",
            NoteKind::Regular,
            "2026-08-20T00:00:00Z",
        ));
        waiting.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FB2",
            NoteKind::FeedbackNeeded,
            "2026-08-20T00:01:00Z",
        ));
        assert!(TicketRow::from(&waiting).feedback_needed);
        assert!(TicketRow::compact(&waiting).feedback_needed);
        assert!(ApiTicket::from(&waiting).feedback_needed);
        let json = serde_json::to_value(TicketRow::compact(&waiting)).unwrap();
        assert_eq!(json["feedback_needed"], true);
        let full_json = serde_json::to_value(ApiTicket::from(&waiting)).unwrap();
        assert_eq!(full_json["feedback_needed"], true);

        waiting.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FB3",
            NoteKind::Regular,
            "2026-08-20T00:02:00Z",
        ));
        assert!(!TicketRow::from(&waiting).feedback_needed);
        assert!(!ApiTicket::from(&waiting).feedback_needed);
    }

    #[test]
    fn legacy_feedback_prefix_is_normalized_on_full_and_compact_wire_shapes() {
        use hotsheet_model::Note;
        let mut waiting = ticket();
        waiting.notes.push(Note {
            id: Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap(),
            kind: NoteKind::Regular,
            created_at: Timestamp::new("2026-08-20T00:00:00Z"),
            edited_at: Timestamp::new("2026-08-20T00:00:00Z"),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "Context first. IMMEDIATE FEEDBACK NEEDED choose one".into(),
        });
        // HS2-RG6Z9H: a mid-line mention is no longer a legacy request on either shape.
        assert!(!TicketRow::from(&waiting).feedback_needed);
        assert_eq!(ApiTicket::from(&waiting).notes[0].kind, NoteKind::Regular);

        waiting.notes[0].text = "Context first.\n\nIMMEDIATE FEEDBACK NEEDED choose one".into();
        assert!(TicketRow::from(&waiting).feedback_needed);
        assert_eq!(
            ApiTicket::from(&waiting).notes[0].kind,
            NoteKind::FeedbackNeeded
        );
    }

    #[test]
    fn compact_row_drops_the_body_and_serialization_omits_it() {
        let mut t = ticket();
        t.details = "a long markdown body".into();

        // A full row carries the body and serializes it.
        let full = TicketRow::from(&t);
        assert_eq!(full.details, "a long markdown body");
        let full_json = serde_json::to_value(&full).unwrap();
        assert_eq!(full_json["details"], "a long markdown body");

        // A compact row clears the body, and the empty string is skipped on the wire
        // (the key is absent, not `""`).
        let compact = TicketRow::compact(&t);
        assert_eq!(compact.details, "");
        let compact_json = serde_json::to_value(&compact).unwrap();
        assert!(compact_json.get("details").is_none());
        // Everything else the list needs is still there.
        assert_eq!(compact_json["slug"], full_json["slug"]);
        assert_eq!(compact_json["status"], "started");
    }

    #[test]
    fn hs2_q2jegk_field_lists_trim_names_and_refuse_unknown_keys() {
        assert_eq!(
            parse_field_list(" slug, title ,,status ").unwrap(),
            ["slug", "title", "status"]
        );
        assert_eq!(parse_field_list("").unwrap(), Vec::<String>::new());
        assert_eq!(parse_field_list(" , ").unwrap(), Vec::<String>::new());
        let error = parse_field_list("slug, titel,bogus, titel").unwrap_err();
        assert_eq!(error.names, ["titel", "bogus", "titel"]);
        assert_eq!(
            error.to_string(),
            "unknown fields: titel, bogus, titel (fields must name ticket row keys such as slug, title, status)"
        );
        assert!(parse_field_list("Title").is_err(), "names are exact keys");
        for name in PROJECTABLE_FIELDS {
            assert_eq!(parse_field_list(name).unwrap(), [*name]);
        }
    }

    #[test]
    fn hs2_q2jegk_projectable_fields_match_both_row_structs() {
        let source = include_str!("wire.rs");
        let mut declared = std::collections::BTreeSet::new();
        for name in ["ApiTicket", "TicketRow"] {
            let start = source.find(&format!("pub struct {name} {{")).unwrap();
            let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
            assert!(
                !body.contains("rename") && !body.contains("flatten"),
                "{name}: a serde rename or flatten changes its keys; teach this test about it"
            );
            declared.extend(body.lines().filter_map(|line| {
                let field = line.trim_start().strip_prefix("pub ")?;
                let (field, _) = field.split_once(':')?;
                field
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                    .then(|| field.to_owned())
            }));
        }
        let listed: std::collections::BTreeSet<String> = PROJECTABLE_FIELDS
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        assert_eq!(
            listed, declared,
            "PROJECTABLE_FIELDS drifted from the row structs"
        );
        let row = serde_json::to_value(TicketRow::from(&ticket())).unwrap();
        for key in row.as_object().unwrap().keys() {
            assert!(PROJECTABLE_FIELDS.contains(&key.as_str()), "{key}");
        }
    }

    #[test]
    fn project_fields_keeps_only_requested_keys_plus_slug() {
        let row = serde_json::to_value(TicketRow::from(&ticket())).unwrap();
        let mut rows = vec![row];
        // Ask for status + title; slug is kept implicitly, everything else dropped.
        project_fields(&mut rows, &["status".into(), "title".into()]);
        let obj = rows[0].as_object().unwrap();
        let keys: std::collections::HashSet<&str> = obj.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            ["slug", "status", "title"].into_iter().collect(),
            "only the requested fields (+ slug) survive"
        );
        assert_eq!(obj["status"], "started");

        // An empty projection is a no-op (the full row is preserved).
        let mut full = vec![serde_json::to_value(TicketRow::from(&ticket())).unwrap()];
        let before = full[0].as_object().unwrap().len();
        project_fields(&mut full, &[]);
        assert_eq!(full[0].as_object().unwrap().len(), before);

        // An unknown field name is ignored (doesn't error, just isn't added).
        let mut r = vec![serde_json::to_value(TicketRow::from(&ticket())).unwrap()];
        project_fields(&mut r, &["nonesuch".into()]);
        let keys: Vec<&String> = r[0].as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            vec!["slug"],
            "only slug remains — the unknown key added nothing"
        );
    }

    /// HS2-DXD7DZ: a compact provider row has exactly the compact store row's keys and
    /// keeps the provider's qualified identity; the full shape is the default.
    #[test]
    fn hs2_dxd7dz_provider_list_rows_match_the_compact_store_row() {
        let ticket = ticket();
        let api = ApiTicket::from_provider(&ticket, "github-main", None);
        let store_row = serde_json::to_value(TicketRow::compact(&ticket)).unwrap();
        let rows = provider_list_rows(std::slice::from_ref(&api), true, &[]);
        let key_set = |value: &serde_json::Value| {
            value
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(key_set(&rows[0]), key_set(&store_row));
        assert_eq!(rows[0]["qualified_id"], api.qualified_id);
        assert_eq!(rows[0]["status"], store_row["status"]);

        let full = provider_list_rows(std::slice::from_ref(&api), false, &[]);
        assert_eq!(full[0], serde_json::to_value(&api).unwrap());
        let projected = provider_list_rows(
            std::slice::from_ref(&api),
            true,
            &["title".into(), "notes".into()],
        );
        assert_eq!(
            key_set(&projected[0]),
            ["slug".to_owned(), "title".to_owned()].into(),
            "fields select from the compact row, which has no notes"
        );
    }

    /// HS2-J4G2WA: the shared compact row keeps a provider ticket's pending write ids, which
    /// drive the list's pending-sync badge, and omits the field when there are none (so a
    /// Git row never has it).
    #[test]
    fn hs2_j4g2wa_compact_provider_row_keeps_pending_operation_ids() {
        let ticket = ticket();
        let mut api = ApiTicket::from_provider(&ticket, "jira-main", None);
        let idle = serde_json::to_value(TicketRow::compact_from_api(&api)).unwrap();
        assert!(idle.get("pending_operation_ids").is_none(), "{idle}");
        assert!(
            serde_json::to_value(TicketRow::compact(&ticket))
                .unwrap()
                .get("pending_operation_ids")
                .is_none()
        );
        api.pending_operation_ids = vec!["op-1".into(), "op-2".into()];
        let pending = serde_json::to_value(TicketRow::compact_from_api(&api)).unwrap();
        assert_eq!(
            pending["pending_operation_ids"],
            serde_json::json!(["op-1", "op-2"])
        );
        assert!(pending.get("notes").is_none(), "{pending}");
    }

    #[test]
    fn api_ticket_carries_typed_enums_and_body() {
        let mut ticket = ticket();
        ticket.claimed_by = Some("codex-1".into());
        ticket.claim_lease_expires_at = Some(Timestamp::new("2026-08-20T00:30:00Z"));
        let api = ApiTicket::from(&ticket);
        assert_eq!(api.priority, Priority::High);
        assert_eq!(api.status, Status::Started);
        assert_eq!(api.title, "Fix flicker");
        assert_eq!(api.schema, ticket.schema);
        assert_eq!(
            api.claim_lease_expires_at.as_deref(),
            Some("2026-08-20T00:30:00Z")
        );
    }

    #[test]
    fn api_ticket_carries_attachment_annotations_for_ai_facing_gets() {
        let mut ticket = ticket();
        ticket.attachments.push(Attachment {
            id: Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap(),
            filename: "evidence.png".into(),
            created_at: Timestamp::new("2026-08-20T00:05:00Z"),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            annotations: vec![MediaAnnotation {
                id: "region-1".into(),
                x: 100,
                y: 200,
                width: 300,
                height: 400,
                start_ms: None,
                end_ms: None,
                text: "Inspect this edge".into(),
                shape: None,
                intents: Vec::new(),
            }],
            crop: None,
        });
        ticket.attachments[0].annotations.push(MediaAnnotation {
            id: "arrow-1".into(),
            x: 100,
            y: 200,
            width: 300,
            height: 1,
            start_ms: None,
            end_ms: None,
            text: "Move here".into(),
            shape: Some(hotsheet_model::AnnotationShape::Arrow {
                points: vec![
                    hotsheet_model::AnnotationPoint { x: 100, y: 200 },
                    hotsheet_model::AnnotationPoint { x: 400, y: 200 },
                ],
                start_head: hotsheet_model::AnnotationArrowHead::None,
                end_head: hotsheet_model::AnnotationArrowHead::Closed,
            }),
            intents: Vec::new(),
        });

        let api = ApiTicket::from(&ticket);
        assert_eq!(api.attachments[0].annotations[0].text, "Inspect this edge");
        let json = serde_json::to_value(api).unwrap();
        assert_eq!(json["attachments"][0]["annotations"][0]["id"], "region-1");
        assert_eq!(json["attachments"][0]["annotations"][0]["x"], 100);
        assert_eq!(
            json["attachments"][0]["annotations"][1]["shape"]["type"],
            "arrow"
        );
    }
}
