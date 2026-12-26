//! Ticket operations over a store — the single implementation of query / create /
//! update / close / claim that every surface (CLI, server, MCP shim) calls, so
//! behavior can't drift between them (`docs/04-core-server-cli.md` §4.5).
//!
//! These are policy-free and synchronous. Wall-clock time is **injected** as a
//! [`Timestamp`] by the caller (which owns a clock), keeping this layer testable.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::str::FromStr;
use std::time::{Duration, Instant};

use hotsheet_model::{
    ClaimEvent, ClaimEventKind, CloseReason, Confidence, Note, NoteKind, Priority,
    ProjectTicketRef, ReviewRequest, StartedPhase, Status, Ticket, Timestamp, Ulid, derive_slug,
};

use crate::claim_gate;
use crate::claim_port;
use crate::store::{FsStore, ManagedCompletionMode, StoreError};

mod claim_provenance;

/// An error from a ticket operation (store I/O or a coordination-policy violation).
#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{slug} is claimed by '{holder}', not '{worker}'{detail}")]
    WrongWorker {
        slug: String,
        holder: String,
        worker: String,
        /// HS2-0M383C: why `worker` no longer holds the ticket when Hot Sheet knows (its claim
        /// was lost after a sync, [`claim_gate::lost_detail`]); empty otherwise.
        detail: String,
    },
    #[error("{0} is not claimed")]
    NotClaimed(String),
    #[error("{slug} cannot be claimed: {reason}")]
    ClaimUnavailable { slug: String, reason: &'static str },
    #[error("a duplicate target is required when the close reason is `duplicate`")]
    DuplicateNeedsTarget,
    #[error("no ticket matching '{0}'")]
    UnknownTicket(String),
    #[error("a ticket cannot block itself ({0})")]
    SelfBlock(String),
    /// The blocker already depends, directly or through other blockers, on the ticket it
    /// would block (HS2-CHH28E).
    #[error(
        "{blocker} already depends on {target}, so it cannot also block {target} (dependency cycle)"
    )]
    BlockerCycle { blocker: String, target: String },
    #[error(
        "Not Working can only be reported for a completed, verified, or archived ticket (found {0:?})"
    )]
    NotWorkingRequiresCompleted(Status),
    #[error("a Not Working report requires a note or at least one evidence attachment")]
    EmptyNotWorkingReport,
    #[error("only a ticket in Trash can be restored (found {0:?})")]
    NotInTrash(Status),
    #[error("invalid ETA: {0}")]
    InvalidEta(String),
    /// HS2-1D5NM4: a claim lease outside `1..=MAX_LEASE_MINUTES`.
    #[error("lease must be 1 to {max} minutes (got {0})", max = MAX_LEASE_MINUTES)]
    InvalidLease(i64),
    /// HS2-1D5NM4: claim, claim-next, renew and release need the caller's own identity.
    #[error(
        "a worker id is required: pass --worker <id> (MCP `worker`) or set HOTSHEET_WORKER_ID, so two agents never share one claim identity"
    )]
    WorkerRequired,
    #[error("stale handoff preflight: {0}")]
    StaleHandoff(&'static str),
    /// HS2-NHEJ10: a claim-next assignment filter that cannot be applied.
    #[error("invalid claim-next assignee filter: {0}")]
    InvalidAssigneeFilter(String),
}

// ---- query -----------------------------------------------------------------------

/// How to order query results.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortKey {
    #[default]
    Id,
    Created,
    Updated,
    Priority,
    Status,
    Title,
    /// Derived completion confidence, least confident first; unscored last (HS2-RD4M29).
    Confidence,
}

impl FromStr for SortKey {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(match s {
            "id" => SortKey::Id,
            "created" => SortKey::Created,
            "updated" => SortKey::Updated,
            "priority" => SortKey::Priority,
            "status" => SortKey::Status,
            "title" => SortKey::Title,
            "confidence" => SortKey::Confidence,
            other => return Err(format!("invalid sort '{other}'")),
        })
    }
}

/// A built-in client collection whose lifecycle membership spans multiple statuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketCollection {
    Queue,
    /// Archived tickets plus `moved` tombstones.
    Archive,
    /// Soft-deleted (`deleted`) tickets awaiting restore or retention purge (HS2-MWDR19).
    Trash,
    /// Every collection except Trash: Queue, Backlog, and Archive (including `moved`
    /// tombstones), for the web client's All Tickets search (HS2-4J6764).
    All,
}

impl TicketCollection {
    /// Collection membership applies to the normalized status before paging (HS2-VYDGSK).
    #[must_use]
    pub fn matches_status(self, status: Status) -> bool {
        match self {
            Self::Queue => !matches!(
                status,
                Status::Backlog | Status::Archive | Status::Deleted | Status::Moved
            ),
            Self::Archive => matches!(status, Status::Archive | Status::Moved),
            Self::Trash => status == Status::Deleted,
            Self::All => status != Status::Deleted,
        }
    }
}

impl FromStr for TicketCollection {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "queue" => Ok(Self::Queue),
            "archive" => Ok(Self::Archive),
            "trash" => Ok(Self::Trash),
            "all" => Ok(Self::All),
            other => Err(format!("invalid collection '{other}'")),
        }
    }
}

/// Filters + sort for a ticket query. Empty/`None` fields don't constrain.
#[derive(Debug, Clone, Default)]
pub struct TicketQuery {
    pub status: Option<Status>,
    /// Built-in multi-status collection filter used before paginating client rows.
    pub collection: Option<TicketCollection>,
    pub priority: Option<Priority>,
    pub category: Option<String>,
    /// A ticket must carry every one of these tags.
    pub tags: Vec<String>,
    /// Case-insensitive substring across slug, title, tags, details, and note text.
    pub text: Option<String>,
    pub up_next_only: bool,
    /// Legacy Open filter. Include unclosed work in active and Backlog statuses.
    pub open_only: bool,
    /// Filter by a specific close reason (the structured, filterable close tag, HS2-61).
    pub close_reason: Option<CloseReason>,
    /// `Some(true)` = only closed tickets (a `close_reason` is set); `Some(false)` = only
    /// tickets with no close reason. `None` doesn't constrain. Distinct from `open_only`
    /// because a ticket can be `completed` without a recorded close outcome.
    pub closed: Option<bool>,
    /// Only tickets this person (git email) is an assignee of (HS2-20).
    pub assignee: Option<String>,
    /// Only tickets this person (git email) has a review request on (HS2-T84F9F).
    pub review_requested: Option<String>,
    /// Only tickets whose review was requested by this person (HS2-NZT80R).
    pub review_by: Option<String>,
    /// Match the user-facing Needs Review state: unanswered feedback or a review request.
    pub needs_review: Option<bool>,
    /// Match tickets whose recorded creator role is AI; missing provenance is not AI (HS2-18QFJ5).
    pub ai_created: Option<bool>,
    /// Store-evaluable `is:` search states; a ticket must be in every one (HS2-VGPV7R).
    pub lifecycles: Vec<crate::TicketLifecycle>,
    /// When `lifecycles` are evaluated; `is:active` compares claim leases with it
    /// (HS2-M9F08J). `None` means the time of evaluation.
    pub lifecycle_now: Option<time::OffsetDateTime>,
    /// A Boolean search the source evaluates itself (HS2-27QCGC), with the text it was
    /// parsed from; the text, not the parsed relative dates, binds a page cursor.
    pub expression: Option<(String, crate::search_expression::SearchExpression)>,
    /// Read-time checkout facts for the expression. They do not bind the cursor.
    pub expression_context: Option<std::sync::Arc<crate::search_expression::CheckoutSearchContext>>,
    /// `Some(true)` = only claimed tickets (a `claimed_by` is set); `Some(false)` = only
    /// unclaimed. `None` doesn't constrain (HS2-89).
    pub claimed: Option<bool>,
    /// `Some(true)` = a non-empty `blocked_reason`; `Some(false)` = no blocked reason.
    /// Dependency eligibility is checked separately (HS2-BSYW6F, docs/03 §3.3).
    pub blocked: Option<bool>,
    /// Only tickets in this group (HS2-PDSHNN, HS2-9KZSD4): a group id, or a name. With
    /// no registry a name matches only legacy name values, compared by the normalized
    /// key so letter case and whitespace runs do not matter; a caller with the project's
    /// registry also passes the ids that name resolves to in `group_ids`. Text that
    /// normalizes to nothing matches no ticket.
    pub group: Option<String>,
    /// Ids whose registry names match `group`; a ticket in any of them also matches.
    /// Ignored without `group`.
    pub group_ids: Vec<String>,
    /// `Some(true)` = only grouped tickets; `Some(false)` = only ungrouped (HS2-PDSHNN).
    pub has_group: Option<bool>,
    /// Only tickets linked to one of these milestone ids (HS2-A820C1). A caller with the
    /// project's registry resolves a title to its id first; `Some(vec![])` matches nothing.
    pub milestone_ids: Option<Vec<String>>,
    /// `Some(true)` = only tickets with a milestone; `Some(false)` = only tickets without.
    pub has_milestone: Option<bool>,
    /// Only tickets whose effective due date is on or before this `YYYY-MM-DD` date
    /// (HS2-A820C1, docs/38 §38.3): their own `due_on` is, or they belong to one of
    /// `due_milestone_ids`, the open milestones of the reading project due by then.
    pub due_before: Option<String>,
    /// With `due_before`: the open milestones whose own date is on or before it.
    pub due_milestone_ids: Vec<String>,
    /// Inclusive ticket timestamp range filters. RFC3339 values compare by instant,
    /// with text comparison for date-only and malformed values (HS2-7T5YT7).
    pub created_after: Option<String>,
    pub created_before: Option<String>,
    pub updated_after: Option<String>,
    pub updated_before: Option<String>,
    pub completed_after: Option<String>,
    pub completed_before: Option<String>,
    pub verified_after: Option<String>,
    pub verified_before: Option<String>,
    /// `Some(true)` matches tickets with at least one attachment; `Some(false)` matches none.
    pub has_attachment: Option<bool>,
    /// `Some(true)` matches tickets with at least one media annotation on an attachment.
    pub has_media_annotation: Option<bool>,
    /// Case-insensitive filename glob patterns. `*` matches any run of characters.
    pub attachment_patterns: Vec<String>,
    /// Inclusive bounds on the derived `latest_confidence` (HS2-RD4M29). Either bound
    /// matches only scored tickets, so an unscored completion never passes a range.
    pub min_confidence: Option<u8>,
    pub max_confidence: Option<u8>,
    pub sort: SortKey,
    /// Reverse the total `(sort key, id)` order while preserving deterministic pagination.
    pub descending: bool,
    /// Cap the number of rows returned (after sort). `None` = no cap.
    pub limit: Option<usize>,
    /// Keyset cursor: return only rows that sort **strictly after** the ticket with this
    /// ULID, in the current `sort` order (with `id` as the stable tiebreaker — the same total
    /// order the index uses). `None` = start at the top. The general form of `limit`, so a
    /// client pages a large store without `OFFSET` (docs/03 §3.5, HS2-TCDTCH). If the cursor
    /// ticket no longer exists, the page is empty (the client should restart from the top).
    pub page_after: Option<Ulid>,
    /// Value-keyset continuation (HS2-74H84S): only rows sorting strictly after this key in
    /// the shared `checkout_order` total order. Unlike `page_after`, it never depends on a
    /// boundary row still existing or keeping its sort values, so editing or purging the
    /// last emitted row cannot end or rewind a traversal.
    pub after_key: Option<crate::checkout_order::AfterKey>,
}

/// Most rows one unpaged store-level list may return (HS2-3JEFQT) — the same ceiling as a
/// checkout read. Larger reads page with `limit` + `page_after`.
pub const STORE_READ_MAX_ROWS: usize = crate::checkout_order::CHECKOUT_READ_MAX_ROWS;

/// Why an unpaged store-level list was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StoreReadBoundError {
    #[error(
        "limit must be at most {STORE_READ_MAX_ROWS}; page larger reads with limit and page_after"
    )]
    LimitTooLarge,
    #[error(
        "more than {STORE_READ_MAX_ROWS} tickets match; pass limit (at most {STORE_READ_MAX_ROWS}) and page with page_after"
    )]
    TooManyRows,
}

/// The bounded-response contract for an unpaged store-level list (HS2-3JEFQT).
///
/// Without a caller `limit`, a read that would exceed [`STORE_READ_MAX_ROWS`] fails rather
/// than serializing the whole store; an explicit `limit` (at most the bound) accepts
/// truncation, which [`StoreReadBound::finish`] reports so the caller can flag it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreReadBound {
    explicit: Option<usize>,
}

impl StoreReadBound {
    /// Validate a caller's `limit`.
    ///
    /// # Errors
    /// [`StoreReadBoundError::LimitTooLarge`] when `limit` exceeds the bound.
    pub fn new(limit: Option<usize>) -> Result<Self, StoreReadBoundError> {
        if limit.is_some_and(|limit| limit > STORE_READ_MAX_ROWS) {
            return Err(StoreReadBoundError::LimitTooLarge);
        }
        Ok(Self { explicit: limit })
    }

    /// The row count to fetch: one past the cap, so overflow is detectable.
    #[must_use]
    pub fn fetch_limit(self) -> usize {
        self.explicit.unwrap_or(STORE_READ_MAX_ROWS) + 1
    }

    /// Cut fetched rows to the cap. Returns whether rows were omitted.
    ///
    /// # Errors
    /// [`StoreReadBoundError::TooManyRows`] when an implicit read overflowed.
    pub fn finish<T>(self, rows: &mut Vec<T>) -> Result<bool, StoreReadBoundError> {
        let cap = self.explicit.unwrap_or(STORE_READ_MAX_ROWS);
        if rows.len() <= cap {
            return Ok(false);
        }
        if self.explicit.is_none() {
            return Err(StoreReadBoundError::TooManyRows);
        }
        rows.truncate(cap);
        Ok(true)
    }
}

/// Parsed bounds shared by the file scan and provider fallback queries.
pub(crate) struct TimestampRange {
    after: Option<Timestamp>,
    before: Option<Timestamp>,
}

impl TimestampRange {
    pub(crate) fn new(after: Option<&str>, before: Option<&str>) -> Self {
        Self {
            after: after.map(Timestamp::new),
            before: before.map(Timestamp::new),
        }
    }

    fn contains(&self, value: Option<&Timestamp>) -> bool {
        let Some(value) = value else {
            return self.after.is_none() && self.before.is_none();
        };
        self.after
            .as_ref()
            .is_none_or(|bound| !value.compare_bound(bound).is_lt())
            && self
                .before
                .as_ref()
                .is_none_or(|bound| !value.compare_bound(bound).is_gt())
    }

    pub(crate) fn contains_text(&self, value: &str) -> bool {
        (self.after.is_none() && self.before.is_none())
            || self.contains(Some(&Timestamp::new(value)))
    }

    /// Like [`Self::contains_text`] for an optional stamp: a ticket without the stamp
    /// matches only an unbounded range, as in the file scan (HS2-85XD8S).
    pub(crate) fn contains_optional_text(&self, value: Option<&str>) -> bool {
        self.contains(value.map(Timestamp::new).as_ref())
    }
}

/// Run a query: read the store, filter, sort, and (if set) cap to `limit`.
pub fn query(store: &FsStore, q: &TicketQuery) -> Result<Vec<Ticket>, StoreError> {
    let mut tickets = store.list_tickets()?;
    // HS2-H5RN1C: a blank filter clears search, as it does in the index.
    let text = q
        .text
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_lowercase);
    let created = TimestampRange::new(q.created_after.as_deref(), q.created_before.as_deref());
    let updated = TimestampRange::new(q.updated_after.as_deref(), q.updated_before.as_deref());
    let completed =
        TimestampRange::new(q.completed_after.as_deref(), q.completed_before.as_deref());
    let verified = TimestampRange::new(q.verified_after.as_deref(), q.verified_before.as_deref());
    let group_keys = q.group.as_deref().map(|input| {
        let mut keys = hotsheet_model::group_filter_keys(input);
        keys.extend(q.group_ids.iter().cloned());
        keys
    });
    // Keep the done set for is_blocked's compatibility signature; the filter itself
    // uses only blocked_reason (HS2-BSYW6F).
    let done: HashSet<Ulid> = tickets
        .iter()
        .filter(|t| is_done(t))
        .map(|t| t.id)
        .collect();
    tickets.retain(|t| {
        q.status.is_none_or(|s| t.status == s)
            && q.collection.is_none_or(|collection| collection.matches_status(t.status))
            && q.priority.is_none_or(|p| t.priority == p)
            && q.category.as_deref().is_none_or(|c| t.category == c)
            // Defensive read-side enforcement for legacy or hand-edited files: Up Next is
            // exclusively an active-work queue, never backlog/archive/completed/etc.
            && (!q.up_next_only || (t.up_next && t.status.is_active()))
            && (!q.open_only || is_unclosed_work(t))
            // Moved tombstones are hidden from lists unless explicitly asked for (docs/03 §3.5).
            && (q.status == Some(Status::Moved)
                || matches!(
                    q.collection,
                    Some(TicketCollection::Archive | TicketCollection::All)
                )
                || t.status != Status::Moved)
            && q.close_reason.is_none_or(|r| t.close_reason == Some(r))
            && q.closed.is_none_or(|want| t.close_reason.is_some() == want)
            && q.assignee
                .as_deref()
                .is_none_or(|a| t.assignees.iter().any(|x| x == a))
            && q.review_requested
                .as_deref()
                .is_none_or(|who| t.review_requests.iter().any(|r| r.who == who))
            && q.review_by.as_deref().is_none_or(|who| {
                t.review_requests
                    .iter()
                    .any(|r| r.requested_by.as_deref() == Some(who))
            })
            && q.needs_review.is_none_or(|want| {
                (t.feedback_needed() || !t.review_requests.is_empty()) == want
            })
            && q.ai_created.is_none_or(|want| {
                t.created_by
                    .as_ref()
                    .is_some_and(hotsheet_model::NoteActor::ai_initiated)
                    == want
            })
            && q.claimed.is_none_or(|want| t.claimed_by.is_some() == want)
            && q.blocked.is_none_or(|want| is_blocked(t, &done) == want)
            && lifecycles_match(&q.lifecycles, t, q.lifecycle_now)
            && q.expression.as_ref().is_none_or(|(_, expression)| {
                let contains = |needle: &str| matches_text(t, needle);
                expression.matches(
                    &search_subject(
                        t,
                        q.lifecycle_now.unwrap_or_else(time::OffsetDateTime::now_utc),
                        &contains,
                    ),
                    q.expression_context.as_deref(),
                )
            })
            && group_keys.as_ref().is_none_or(|keys| {
                t.group
                    .as_deref()
                    .is_some_and(|value| keys.contains(&hotsheet_model::group_value_key(value)))
            })
            && q.has_group.is_none_or(|want| t.group.is_some() == want)
            && q.milestone_ids.as_ref().is_none_or(|ids| {
                t.milestone
                    .as_ref()
                    .is_some_and(|milestone| ids.contains(milestone))
            })
            && q.has_milestone
                .is_none_or(|want| t.milestone.is_some() == want)
            && q.due_before.as_deref().is_none_or(|date| {
                due_on_or_before(t.due_on.as_deref(), date)
                    || t
                        .milestone
                        .as_ref()
                        .is_some_and(|milestone| q.due_milestone_ids.contains(milestone))
            })
            && created.contains(Some(&t.created_at))
            && updated.contains(Some(&t.updated_at))
            && completed.contains(t.completed_at.as_ref())
            && verified.contains(t.verified_at.as_ref())
            && confidence_in_range(latest_confidence(t), q.min_confidence, q.max_confidence)
            && q.has_attachment.is_none_or(|want| t.attachments.is_empty() != want)
            && q.has_media_annotation.is_none_or(|want| {
                t.attachments.iter().any(|attachment| !attachment.annotations.is_empty()) == want
            })
            && q.attachment_patterns.iter().all(|pattern| {
                t.attachments.iter().any(|attachment| filename_glob_matches(pattern, &attachment.filename))
            })
            && q.tags.iter().all(|tag| t.tags.iter().any(|x| x == tag))
            && text.as_deref().is_none_or(|needle| matches_text(t, needle))
    });
    if let Some(after) = &q.after_key {
        tickets.retain(|ticket| {
            let mut row = crate::wire::TicketRow::from(ticket);
            row.set_connection(&after.connection_id);
            crate::checkout_order::compare(
                &crate::checkout_order::MergeKey::from_row(&row),
                &after.key,
                q.sort,
                q.descending,
            )
            .is_gt()
        });
    }
    sort_tickets(&mut tickets, q.sort, q.descending);
    // Keyset: drop everything up to and including the cursor row (HS2-TCDTCH). A missing
    // cursor id yields an empty page — the client restarts from the top.
    if let Some(cursor) = q.page_after {
        match tickets.iter().position(|t| t.id == cursor) {
            Some(pos) => {
                tickets.drain(..=pos);
            }
            None => tickets.clear(),
        }
    }
    if let Some(n) = q.limit {
        tickets.truncate(n);
    }
    Ok(tickets)
}

pub fn filename_glob_matches(pattern: &str, filename: &str) -> bool {
    let pattern = pattern.to_lowercase();
    let filename = filename.to_lowercase();
    if !pattern.contains('*') {
        return filename.contains(&pattern);
    }
    // HS2-QZCX05: like SQL `LIKE` with `*` as `%`. The text before the first `*` is a
    // prefix and the text after the last one a suffix (they may not overlap); the parts in
    // between appear in order in what is left. Anchoring the last part at its first
    // occurrence wrongly refused `*o` for "photo".
    let parts: Vec<&str> = pattern.split('*').collect();
    let (Some((first, rest)), true) = (parts.split_first(), parts.len() >= 2) else {
        return false;
    };
    let Some((last, middle)) = rest.split_last() else {
        return false;
    };
    let Some(remainder) = filename.strip_prefix(first) else {
        return false;
    };
    let Some(mut remainder) = remainder.strip_suffix(last) else {
        return false;
    };
    for part in middle.iter().filter(|part| !part.is_empty()) {
        let Some(index) = remainder.find(part) else {
            return false;
        };
        remainder = &remainder[index + part.len()..];
    }
    true
}

/// A shareable ULID-or-slug lookup for one store (HS2-HEKMKH). A caller that holds the
/// store's index injects its index-backed, verify-then-fallback resolver (for example
/// into a [`crate::GitProvider`] the server builds); without one, [`TicketResolver::walk`]
/// uses [`resolve`]. Every resolver must return what [`resolve`] would for the store.
#[derive(Clone)]
pub struct TicketResolver(std::sync::Arc<ResolveFn>);

/// The lookup a [`TicketResolver`] wraps.
type ResolveFn = dyn Fn(&str) -> Result<Option<Ticket>, StoreError> + Send + Sync;

impl TicketResolver {
    /// Wrap an injected lookup.
    pub fn new(
        resolve: impl Fn(&str) -> Result<Option<Ticket>, StoreError> + Send + Sync + 'static,
    ) -> Self {
        Self(std::sync::Arc::new(resolve))
    }

    /// The index-free lookup: [`resolve`] over `store`.
    pub fn walk(store: FsStore) -> Self {
        Self::new(move |needle| resolve(&store, needle))
    }

    /// Resolve `needle` (a ULID or slug).
    pub fn resolve(&self, needle: &str) -> Result<Option<Ticket>, StoreError> {
        (self.0)(needle)
    }
}

impl std::fmt::Debug for TicketResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TicketResolver(..)")
    }
}

/// Resolve a ticket by ULID (exact) or by slug (case-insensitive).
///
/// A slug is found by [`FsStore::find_ticket_by_slug`], a pre-filtered walk of the store.
/// Callers that hold a store index resolve through `hotsheet_index::resolve_ticket`
/// instead, which reads only the indexed candidate file (HS2-ZXFNE6).
pub fn resolve(store: &FsStore, needle: &str) -> Result<Option<Ticket>, StoreError> {
    if let Ok(id) = Ulid::from_string(needle) {
        return match store.read_ticket(&id) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.is_io_kind(std::io::ErrorKind::NotFound) => Ok(None),
            Err(e) => Err(e),
        };
    }
    store.find_ticket_by_slug(needle)
}

pub(crate) fn matches_text(t: &Ticket, needle_lower: &str) -> bool {
    t.slug.to_lowercase().contains(needle_lower)
        || t.legacy_number
            .as_ref()
            .is_some_and(|number| number.to_lowercase().contains(needle_lower))
        || t.title.to_lowercase().contains(needle_lower)
        || t.tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(needle_lower))
        || t.details.to_lowercase().contains(needle_lower)
        || t.notes
            .iter()
            .any(|n| n.text.to_lowercase().contains(needle_lower))
        || t.attachments
            .iter()
            .any(|attachment| attachment.filename.to_lowercase().contains(needle_lower))
}

/// Whether a derived confidence satisfies the optional inclusive bounds (HS2-RD4M29).
pub fn confidence_in_range(value: Option<Confidence>, min: Option<u8>, max: Option<u8>) -> bool {
    if min.is_none() && max.is_none() {
        return true;
    }
    value.is_some_and(|score| {
        min.is_none_or(|min| score.get() >= min) && max.is_none_or(|max| score.get() <= max)
    })
}

fn sort_tickets(tickets: &mut [Ticket], key: SortKey, descending: bool) {
    // Every order is total and deterministic, matching the index. Workspace-facing categorical
    // sorts keep recent-first ties regardless of their primary direction.
    match key {
        SortKey::Id => tickets.sort_by(|a, b| {
            let order = a.id.cmp(&b.id);
            if descending { order.reverse() } else { order }
        }),
        SortKey::Created => tickets.sort_by(|a, b| {
            let order = a
                .created_at
                .sort_key()
                .cmp(&b.created_at.sort_key())
                .then(a.id.cmp(&b.id));
            if descending { order.reverse() } else { order }
        }),
        SortKey::Updated => tickets.sort_by(|a, b| {
            let order = a
                .updated_at
                .sort_key()
                .cmp(&b.updated_at.sort_key())
                .then(a.id.cmp(&b.id));
            if descending { order.reverse() } else { order }
        }),
        SortKey::Priority => tickets.sort_by(|a, b| {
            directed_order(
                priority_rank(a.priority).cmp(&priority_rank(b.priority)),
                descending,
            )
            .then_with(|| b.updated_at.sort_key().cmp(&a.updated_at.sort_key()))
            .then(a.id.cmp(&b.id))
        }),
        SortKey::Status => tickets.sort_by(|a, b| {
            directed_order((a.status as u8).cmp(&(b.status as u8)), descending)
                .then_with(|| b.updated_at.sort_key().cmp(&a.updated_at.sort_key()))
                .then(a.id.cmp(&b.id))
        }),
        // HS2-CC8MBX: title order folds ASCII case only (docs/03), like the index's
        // SQLite lower() and `checkout_order`, so a page and its keyset agree.
        SortKey::Title => tickets.sort_by(|a, b| {
            directed_order(
                a.title
                    .to_ascii_lowercase()
                    .cmp(&b.title.to_ascii_lowercase()),
                descending,
            )
            .then_with(|| b.updated_at.sort_key().cmp(&a.updated_at.sort_key()))
            .then(a.id.cmp(&b.id))
        }),
        SortKey::Confidence => {
            let rank = |t: &Ticket| {
                crate::checkout_order::confidence_rank(latest_confidence(t).map(Confidence::get))
            };
            tickets.sort_by(|a, b| {
                directed_order(rank(a).cmp(&rank(b)), descending)
                    .then_with(|| b.updated_at.sort_key().cmp(&a.updated_at.sort_key()))
                    .then(a.id.cmp(&b.id))
            });
        }
    }
}

fn directed_order(order: std::cmp::Ordering, descending: bool) -> std::cmp::Ordering {
    if descending { order.reverse() } else { order }
}

/// The [`crate::LifecycleFacts`] of a stored ticket at `now`.
pub fn lifecycle_facts(t: &Ticket, now: time::OffsetDateTime) -> crate::LifecycleFacts<'_> {
    crate::LifecycleFacts {
        lease_active: crate::lifecycle::lease_active(
            t.status,
            t.claimed_by.is_some(),
            t.claim_lease_expires_at.as_ref().map(Timestamp::as_str),
            now,
        ),
        status: t.status,
        up_next: t.up_next,
        needs_review: t.feedback_needed() || !t.review_requests.is_empty(),
        ai_created: t
            .created_by
            .as_ref()
            .is_some_and(hotsheet_model::NoteActor::ai_initiated),
        blocked_reason: t.blocked_reason.as_deref(),
        close_reason: t.close_reason,
    }
}

/// What a [`crate::search_expression::SearchExpression`] reads from a stored ticket.
pub fn search_subject<'a>(
    t: &'a Ticket,
    now: time::OffsetDateTime,
    contains_text: &'a dyn Fn(&str) -> bool,
) -> crate::search_expression::SearchSubject<'a> {
    crate::search_expression::SearchSubject {
        lifecycle: lifecycle_facts(t, now),
        feedback_needed: t.feedback_needed(),
        tags: &t.tags,
        group: t.group.as_deref(),
        milestone: t.milestone.as_deref(),
        due_on: t.due_on.as_deref(),
        slug: &t.slug,
        category: &t.category,
        created_by: t.created_by.as_ref(),
        priority: t.priority,
        attachment_names: t.attachments.iter().map(|a| a.filename.as_str()).collect(),
        has_media_annotation: t.attachments.iter().any(|a| !a.annotations.is_empty()),
        created_at: Some(t.created_at.as_str()),
        updated_at: Some(t.updated_at.as_str()),
        completed_at: t.completed_at.as_ref().map(Timestamp::as_str),
        verified_at: t.verified_at.as_ref().map(Timestamp::as_str),
        contains_text,
    }
}

fn lifecycles_match(
    states: &[crate::TicketLifecycle],
    t: &Ticket,
    now: Option<time::OffsetDateTime>,
) -> bool {
    if states.is_empty() {
        return true;
    }
    let facts = lifecycle_facts(t, now.unwrap_or_else(time::OffsetDateTime::now_utc));
    states.iter().all(|state| state.matches(&facts))
}

/// A ticket whose workflow status is open, regardless of its close outcome.
pub fn is_open(t: &Ticket) -> bool {
    !matches!(
        t.status,
        Status::Completed | Status::Verified | Status::Deleted | Status::Archive | Status::Moved
    )
}

/// Legacy Open listing and claim admission also exclude a recorded close outcome.
fn is_unclosed_work(t: &Ticket) -> bool {
    t.close_reason.is_none() && is_open(t)
}

/// Whether automatic selection (claim-next, the cross-source queue, distributed claim-next,
/// and dispatcher assignment) may pick this ticket: open and not parked in Backlog
/// (HS2-K6Q8TW). An exact claim can take and start unclosed Backlog work (HS2-K6KG1T).
pub fn auto_selectable(t: &Ticket) -> bool {
    is_unclosed_work(t) && t.status != Status::Backlog
}

/// A ticket whose work is finished (a `blocked_by` dependency is satisfied by this).
pub fn is_done(t: &Ticket) -> bool {
    matches!(t.status, Status::Completed | Status::Verified)
}

/// Highest → lowest as 0 → 4, for sorting/selection.
pub fn priority_rank(p: Priority) -> u8 {
    match p {
        Priority::Highest => 0,
        Priority::High => 1,
        Priority::Default => 2,
        Priority::Low => 3,
        Priority::Lowest => 4,
    }
}

/// Whether a stored own due date is a calendar date on or before `date` (HS2-A820C1).
/// A hand-edited value that is not a date is never due.
pub fn due_on_or_before(due_on: Option<&str>, date: &str) -> bool {
    due_on.is_some_and(|due| hotsheet_model::parse_due_on(due).is_some() && due <= date)
}

// ---- create ----------------------------------------------------------------------

/// Fields for a new ticket. `title` + `category` are the essentials; the rest default.
#[derive(Debug, Clone, Default)]
pub struct NewTicket {
    pub title: String,
    pub category: String,
    pub priority: Priority,
    pub status: Status,
    pub details: String,
    pub tags: Vec<String>,
    pub up_next: bool,
    /// Blockers, already resolved to ULIDs (see [`resolve_blockers`]).
    pub blocked_by: Vec<Ulid>,
    /// The group to create the ticket in (HS2-PDSHNN); empty text means ungrouped.
    pub group: Option<String>,
    /// The milestone id to create the ticket in (HS2-A820C1); callers with a project
    /// registry resolve a title to its id first.
    pub milestone: Option<String>,
    /// The ticket's own due date, `YYYY-MM-DD` (HS2-A820C1).
    pub due_on: Option<String>,
}

/// Expand leading `[tag]` title shorthand for every core-backed creation path.
///
/// Existing tags keep their order. Extracted tags are whitespace-normalized with
/// hyphens and appended once. `\[` escapes a literal leading bracket, malformed or
/// empty groups stop extraction, and an all-tag title remains literal so creation
/// never silently produces an empty title.
pub fn normalize_new_ticket_input(mut new: NewTicket) -> NewTicket {
    let original = new.title.trim().to_string();
    if let Some(literal) = original.strip_prefix("\\[") {
        new.title = format!("[{literal}");
        dedupe_tags(&mut new.tags);
        return new;
    }

    let mut rest = original.as_str();
    let mut extracted = Vec::new();
    while let Some(after_open) = rest.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            break;
        };
        let content = &after_open[..close];
        if content.is_empty() || content.contains('[') {
            break;
        }
        let tag = content.split_whitespace().collect::<Vec<_>>().join("-");
        if tag.is_empty() {
            break;
        }
        extracted.push(tag);
        rest = after_open[close + 1..].trim_start();
    }

    if !extracted.is_empty() && !rest.is_empty() {
        new.title = rest.trim().to_string();
        new.tags.extend(extracted);
    } else {
        new.title = original;
    }
    dedupe_tags(&mut new.tags);
    new
}

fn dedupe_tags(tags: &mut Vec<String>) {
    let mut unique = Vec::with_capacity(tags.len());
    for tag in tags.drain(..) {
        if !unique.contains(&tag) {
            unique.push(tag);
        }
    }
    *tags = unique;
}

/// Resolve slug-or-ULID `needles` to blocker ULIDs, rejecting unknown tickets and
/// (when `target` is given) a self-reference. Deduplicates while preserving order.
/// Surfaces call this to turn user-facing strings into the `Vec<Ulid>` the model
/// stores, mirroring how `duplicate_of` is resolved on close.
pub fn resolve_blockers(
    store: &FsStore,
    target: Option<&Ulid>,
    needles: &[String],
) -> Result<Vec<Ulid>, OpError> {
    resolve_blockers_with(target, needles, |needle| resolve(store, needle))
}

/// [`resolve_blockers`] through a caller-supplied resolver: the server passes its
/// index-backed, verify-then-fallback lookup (HS2-HEKMKH) so a blocker reference does not
/// walk the store.
pub fn resolve_blockers_with(
    target: Option<&Ulid>,
    needles: &[String],
    mut resolve: impl FnMut(&str) -> Result<Option<Ticket>, StoreError>,
) -> Result<Vec<Ulid>, OpError> {
    let mut ids = Vec::with_capacity(needles.len());
    let mut blockers = Vec::with_capacity(needles.len());
    for n in needles {
        let t = resolve(n)?.ok_or_else(|| OpError::UnknownTicket(n.clone()))?;
        if target == Some(&t.id) {
            return Err(OpError::SelfBlock(t.slug));
        }
        if !ids.contains(&t.id) {
            ids.push(t.id);
            blockers.push(t);
        }
    }
    if let Some(target) = target {
        refuse_blocker_cycle(target, &blockers, &mut resolve)?;
    }
    Ok(ids)
}

/// Refuse a blocker set that would close a dependency cycle (HS2-CHH28E): walk each new
/// blocker's own `blocked_by` chain through the caller's resolver, and fail when it reaches
/// `target`. A blocker that no longer resolves ends its branch rather than failing the write,
/// and the visited set bounds the walk on an already-cyclic store.
fn refuse_blocker_cycle(
    target: &Ulid,
    blockers: &[Ticket],
    resolve: &mut impl FnMut(&str) -> Result<Option<Ticket>, StoreError>,
) -> Result<(), OpError> {
    for blocker in blockers {
        let mut visited = HashSet::from([blocker.id]);
        let mut pending: Vec<Ulid> = blocker.blocked_by.clone();
        while let Some(id) = pending.pop() {
            if &id == target {
                let target_slug =
                    resolve(&id.to_string())?.map_or_else(|| id.to_string(), |ticket| ticket.slug);
                return Err(OpError::BlockerCycle {
                    blocker: blocker.slug.clone(),
                    target: target_slug,
                });
            }
            if !visited.insert(id) {
                continue;
            }
            if let Some(next) = resolve(&id.to_string())? {
                pending.extend(next.blocked_by.iter().copied());
            }
        }
    }
    Ok(())
}

/// Create + write a ticket with a caller-minted id, at time `now`, with no recorded creator.
pub fn create(
    store: &FsStore,
    id: Ulid,
    prefix: &str,
    now: Timestamp,
    new: NewTicket,
) -> Result<Ticket, StoreError> {
    create_by(store, id, prefix, now, new, None)
}

/// [`create`], recording who created the ticket (HS2-9FPHWY). `None` is an unspecified
/// caller and leaves the creator unknown; it is never assumed to be a person or an AI.
pub fn create_by(
    store: &FsStore,
    id: Ulid,
    prefix: &str,
    now: Timestamp,
    new: NewTicket,
    created_by: Option<hotsheet_model::NoteActor>,
) -> Result<Ticket, StoreError> {
    create_prepared(store, id, prefix, now, new, created_by, |_| {})
}

/// HS2-D8N1AD: [`create_by`] with `prepare` filling fields `NewTicket` does not carry (a
/// transfer's operation id and origin) before the one write that creates the ticket, so the
/// ticket never exists without them.
pub fn create_prepared(
    store: &FsStore,
    id: Ulid,
    prefix: &str,
    now: Timestamp,
    new: NewTicket,
    created_by: Option<hotsheet_model::NoteActor>,
    prepare: impl FnOnce(&mut Ticket),
) -> Result<Ticket, StoreError> {
    let new = normalize_new_ticket_input(new);
    let group = match new.group.as_deref() {
        Some(name) => hotsheet_model::normalize_group_name(name)?,
        None => None,
    };
    let milestone = new
        .milestone
        .as_deref()
        .map(hotsheet_model::validate_milestone_id)
        .transpose()?;
    let due_on = new
        .due_on
        .as_deref()
        .map(hotsheet_model::validate_due_on)
        .transpose()?;
    let mut t = Ticket::new(
        id,
        derive_slug(&id, prefix),
        new.title,
        new.category,
        now.clone(),
        now,
    );
    t.priority = new.priority;
    t.status = new.status;
    t.started_phase = (new.status == Status::Started).then_some(StartedPhase::Analyzing);
    t.details = new.details;
    t.tags = new.tags;
    t.up_next = new.up_next && t.status.is_active();
    t.blocked_by = new.blocked_by;
    t.group = group;
    t.milestone = milestone;
    t.due_on = due_on;
    t.created_by = created_by;
    prepare(&mut t);
    store.write_ticket_committing(&t)?;
    Ok(t)
}

// ---- update ----------------------------------------------------------------------

/// A partial update; `None` leaves a field unchanged.
#[derive(Debug, Clone, Default)]
pub struct TicketPatch {
    pub title: Option<String>,
    pub details: Option<String>,
    pub category: Option<String>,
    pub priority: Option<Priority>,
    pub status: Option<Status>,
    /// Absent leaves the phase unchanged; present `None` clears it.
    pub started_phase: Option<Option<StartedPhase>>,
    pub tags: Option<Vec<String>>,
    pub up_next: Option<bool>,
    /// Replace the blocker set (already resolved to ULIDs); `Some(vec![])` clears it.
    pub blocked_by: Option<Vec<Ulid>>,
    /// Replace explicit follow-up targets; absent leaves the relation unchanged.
    pub follow_ups: Option<Vec<ProjectTicketRef>>,
    /// Absent leaves the reason unchanged; present `None` clears it.
    pub blocked_reason: Option<Option<String>>,
    /// Absent leaves the group unchanged; present `None` (or empty text) clears it
    /// (HS2-PDSHNN). Callers that know the store's other groups pass the spelling
    /// [`crate::groups::resolve_group_change`] chose.
    pub group: Option<Option<String>>,
    /// Absent leaves the milestone link unchanged; present `None` clears it (HS2-A820C1).
    /// Holds a milestone id: callers with a project registry resolve titles first.
    pub milestone: Option<Option<String>>,
    /// Absent leaves the own due date unchanged; present `None` clears it (HS2-A820C1).
    pub due_on: Option<Option<String>>,
    /// Who is making the change; stamped on the status-transition activity it produces
    /// (HS2-32QDZ3). Never a field change by itself.
    pub actor: Option<hotsheet_model::NoteActor>,
}

/// Apply a patch to an existing ticket and write it. A move to a terminal status
/// stamps `completed_at`/`verified_at`. Bumps `updated_at` to `now` when any
/// substantive state changes; queue and priority-only changes preserve it so visual
/// organization does not masquerade as recent ticket content/activity.
pub fn update(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    patch: TicketPatch,
) -> Result<Ticket, StoreError> {
    update_if(store, id, now, patch, |_| Ok(()))
}

/// [`update`], gated on `precondition` seeing the ticket as read inside the ticket
/// transaction. A caller's optimistic-concurrency check belongs here, not before the
/// call: a check made before the lock misses a write that lands in between (HS2-W3JD5K).
/// A failed precondition writes nothing.
pub fn update_if<E: From<StoreError>>(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    patch: TicketPatch,
    precondition: impl FnOnce(&Ticket) -> Result<(), E>,
) -> Result<Ticket, E> {
    // Validate before the transaction so an invalid group name writes nothing.
    let group = match patch.group {
        Some(Some(name)) => Some(
            hotsheet_model::normalize_group_name(&name)
                .map_err(StoreError::from)
                .map_err(E::from)?,
        ),
        Some(None) => Some(None),
        None => None,
    };
    let milestone = patch
        .milestone
        .map(|value| {
            value
                .as_deref()
                .map(hotsheet_model::validate_milestone_id)
                .transpose()
        })
        .transpose()
        .map_err(StoreError::from)
        .map_err(E::from)?;
    let due_on = patch
        .due_on
        .map(|value| {
            value
                .as_deref()
                .map(hotsheet_model::validate_due_on)
                .transpose()
        })
        .transpose()
        .map_err(StoreError::from)
        .map_err(E::from)?;
    store.with_ticket_transaction(|| {
        let mut t = store.read_ticket(id)?;
        precondition(&t)?;
        // HS2-NMZX5D: durable history is authoritative even after a claim-loss notice
        // was acknowledged. Only the losing AI's work-progress mutations are refused.
        if (patch.started_phase.is_some()
            || matches!(
                patch.status,
                Some(Status::Started | Status::Completed | Status::Verified)
            ))
            && let Some(worker) = patch
                .actor
                .as_ref()
                .filter(|actor| actor.role == hotsheet_model::AttachmentActorRole::Ai)
                .and_then(|actor| actor.id.as_deref())
            && claim_gate::lost_after_sync(&t, worker).is_some()
        {
            return Err(StoreError::ClaimLostAfterSync {
                slug: t.slug.clone(),
                detail: claim_gate::lost_detail(&t, worker),
            }
            .into());
        }
        if matches!(patch.status, Some(Status::Completed | Status::Verified)) {
            guard_ordinary_completion(store, &t)?;
        } else if is_open(&t)
            && matches!(
                patch.status,
                Some(Status::Deleted | Status::Archive | Status::Moved)
            )
        {
            guard_ordinary_retirement(store, &t)?;
        }
        let before = t.clone();
        let previous_phase = t.started_phase;
        if let Some(v) = group {
            t.group = v;
        }
        if let Some(v) = milestone {
            t.milestone = v;
        }
        if let Some(v) = due_on {
            t.due_on = v;
        }
        if let Some(v) = patch.title {
            t.title = v;
        }
        if let Some(v) = patch.details {
            t.details = v;
        }
        if let Some(v) = patch.category {
            t.category = v;
        }
        if let Some(v) = patch.priority {
            t.priority = v;
        }
        if let Some(v) = patch.tags {
            t.tags = v;
        }
        if let Some(v) = patch.up_next {
            t.up_next = v;
        }
        if let Some(v) = patch.blocked_by {
            t.blocked_by = v;
        }
        if let Some(v) = patch.follow_ups {
            t.follow_ups = v;
        }
        if let Some(v) = patch.blocked_reason {
            t.blocked_reason = v.and_then(|reason| {
                let normalized = reason.trim();
                (!normalized.is_empty()).then(|| normalized.to_string())
            });
        }
        // HS2-QZVKDV: recording progress on open work that has not started starts it, so a
        // session that reports a phase cannot leave its ticket Not Started. A phase never
        // reopens closed work: that, or a phase beside another status, is still refused.
        let implicit_start = patch.status.is_none()
            && matches!(patch.started_phase, Some(Some(_)))
            && matches!(t.status, Status::NotStarted | Status::Backlog);
        if let Some(status) = patch.status.or(implicit_start.then_some(Status::Started)) {
            apply_status(
                &mut t,
                status,
                &now,
                patch.started_phase.is_none(),
                patch.actor.as_ref(),
            );
        }
        if let Some(phase) = patch.started_phase {
            if t.status == Status::Started {
                t.started_phase = phase;
            } else if phase.is_some() {
                // HS2-K6KG1T: a phase is progress within Started. Refuse it on any other
                // status instead of dropping it while reporting success.
                return Err(StoreError::StartedPhaseRequiresStarted {
                    slug: t.slug.clone(),
                    status: status_label(t.status),
                }
                .into());
            }
        }
        if t.status == Status::Started && t.started_phase != previous_phase {
            append_started_phase_transition(&mut t, previous_phase, &now);
            stamp_last_note_actor(&mut t, patch.actor.as_ref());
        }
        // Also covers `--up-next` on an already-inactive ticket when no status is present in
        // this patch. Up Next is only meaningful for not_started/started.
        if !t.status.is_active() {
            t.up_next = false;
            if !keeps_backlog_claim(before.status, t.status) {
                end_claim(&mut t, &now);
            }
        }
        if t == before {
            // Nothing to persist (for example the empty patch of a note-only API update):
            // skip the rewrite and its git commit entirely (HS2-0DH8ZS).
            return Ok(t);
        }
        if has_substantive_change(&before, &t) {
            t.updated_at = now;
        }
        store.write_ticket_committing(&t)?;
        Ok(t)
    })
}

/// HS2-GC7T9C: a claim that kept a Backlog ticket's status (an automation rule's session)
/// survives edits that leave the ticket in Backlog. Moving work into Backlog still ends its
/// claim (HS2-K6KG1T): only a ticket that was Backlog before and after the edit keeps it.
fn keeps_backlog_claim(before: Status, after: Status) -> bool {
    before == Status::Backlog && after == Status::Backlog
}

fn apply_status(
    t: &mut Ticket,
    s: Status,
    now: &Timestamp,
    phase_is_implicit: bool,
    actor: Option<&hotsheet_model::NoteActor>,
) {
    let previous_status = t.status;
    t.status = s;
    if s != Status::Started {
        t.started_phase = None;
    } else if previous_status != Status::Started && phase_is_implicit {
        t.started_phase = Some(StartedPhase::Analyzing);
    }
    if s.is_active() {
        // An explicit active status begins (or repairs) the current work cycle.
        // Clear terminal-only timestamps even when the ticket is already active so
        // repeating `edit --status started|not_started` safely normalizes legacy
        // tickets that were reopened before this invariant was enforced.
        t.completed_at = None;
        t.verified_at = None;
    }
    match s {
        Status::Completed if t.completed_at.is_none() => t.completed_at = Some(now.clone()),
        Status::Verified if t.verified_at.is_none() => t.verified_at = Some(now.clone()),
        _ => {}
    }
    if s != previous_status {
        append_status_transition(t, previous_status, s, now);
        stamp_last_note_actor(t, actor);
    }
    // Leaving the active set (not_started/started) drops it off Up Next — applied after
    // any up_next in this same patch, so a move out of active always wins (HS2-55610S).
    if !s.is_active() {
        t.up_next = false;
        if !keeps_backlog_claim(previous_status, s) {
            end_claim(t, now);
        }
    } else if t.close_reason.is_some() {
        // Reopening — moving back to an active status — clears the close annotation
        // (close_reason/closed_at/duplicate_of), per HS2-61.
        t.close_reason = None;
        t.closed_at = None;
        t.duplicate_of = None;
    }
    // Reopening a closed ticket ends any stale claim. Backlog is still open work, so
    // starting it keeps its holder's claim (HS2-K6KG1T).
    if s.is_active() && !previous_status.is_active() && previous_status != Status::Backlog {
        end_claim(t, now);
    }
}

/// Apply the same terminal status mutation to an isolated Git candidate.
pub(crate) fn prepare_completed_status(
    ticket: &mut Ticket,
    now: &Timestamp,
    actor: Option<&hotsheet_model::NoteActor>,
) {
    apply_status(ticket, Status::Completed, now, true, actor);
    ticket.updated_at = now.clone();
}

/// Read policy under the caller's ticket transaction, before changing the ticket or its claim.
fn guard_ordinary_completion(store: &FsStore, ticket: &Ticket) -> Result<(), StoreError> {
    if !matches!(ticket.status, Status::Completed | Status::Verified)
        && store.metadata()?.managed_completion == Some(ManagedCompletionMode::CooperativeGit)
    {
        return Err(StoreError::ManagedCompletionRequired {
            slug: ticket.slug.clone(),
        });
    }
    Ok(())
}

/// Managed authority cannot be hidden or moved through an ordinary transfer.
pub(crate) fn guard_ordinary_retirement(
    store: &FsStore,
    ticket: &Ticket,
) -> Result<(), StoreError> {
    if store.metadata()?.managed_completion == Some(ManagedCompletionMode::CooperativeGit) {
        return Err(StoreError::ManagedLifecycleUnsupported {
            slug: ticket.slug.clone(),
        });
    }
    Ok(())
}

/// Append a newly created follow-up to its source without losing concurrent links.
/// Call only after the target creation has succeeded; a failed target create cannot
/// leave a source relation behind (HS2-2Z11A5).
pub fn add_follow_up(
    store: &FsStore,
    source: &Ulid,
    target: ProjectTicketRef,
    now: Timestamp,
) -> Result<Ticket, StoreError> {
    store.with_ticket_transaction(|| {
        let mut ticket = store.read_ticket(source)?;
        if ticket.follow_ups.contains(&target) {
            return Ok(ticket);
        }
        ticket.follow_ups.push(target);
        ticket.updated_at = now;
        store.write_ticket_committing(&ticket)?;
        Ok(ticket)
    })
}

/// Record or advance a link from an orchestration ticket to a target ticket
/// (HS2-AZ15GA). Idempotent by subject: the same target ticket (matched by create
/// operation or native id) is merged, never duplicated, and never moves backwards.
/// Nothing is written when the stored link already says as much.
pub fn upsert_orchestration_link(
    store: &FsStore,
    source: &Ulid,
    link: hotsheet_model::OrchestrationLink,
    now: Timestamp,
) -> Result<Ticket, StoreError> {
    store.with_ticket_transaction(|| {
        let mut ticket = store.read_ticket(source)?;
        match ticket
            .orchestration_links
            .iter_mut()
            .find(|existing| existing.same_subject(&link))
        {
            Some(existing) => {
                let merged = existing.merged_with(&link);
                if *existing == merged {
                    return Ok(ticket);
                }
                *existing = merged;
            }
            None => ticket.orchestration_links.push(link),
        }
        ticket.updated_at = now;
        store.write_ticket_committing(&ticket)?;
        Ok(ticket)
    })
}

/// Remove every link to one target ticket; removing an absent link writes nothing.
/// The target ticket itself is never touched (HS2-AZ15GA).
pub fn remove_orchestration_link(
    store: &FsStore,
    source: &Ulid,
    link: &hotsheet_model::OrchestrationLink,
    now: Timestamp,
) -> Result<Ticket, StoreError> {
    store.with_ticket_transaction(|| {
        let mut ticket = store.read_ticket(source)?;
        let before = ticket.orchestration_links.len();
        ticket
            .orchestration_links
            .retain(|existing| !existing.same_subject(link));
        if ticket.orchestration_links.len() == before {
            return Ok(ticket);
        }
        ticket.updated_at = now;
        store.write_ticket_committing(&ticket)?;
        Ok(ticket)
    })
}

fn has_substantive_change(before: &Ticket, after: &Ticket) -> bool {
    let mut before = before.clone();
    let after = after.clone();
    before.up_next = after.up_next;
    before.priority = after.priority;
    // Grouping is organization, like the queue flag (HS2-PDSHNN).
    before.group.clone_from(&after.group);
    // So are the milestone link and the own due date (HS2-A820C1, docs/38 §38.2-§38.3).
    before.milestone.clone_from(&after.milestone);
    before.due_on.clone_from(&after.due_on);
    before.updated_at = after.updated_at.clone();
    before != after
}

/// HS2-K6KG1T: the notice an edit gives when it ended a claim, because the ticket left the
/// active statuses. An edit never drops a claim without saying so. `None` when `before` held
/// no claim or `after` still does.
pub fn claim_released_by_edit_notice(before: &Ticket, after: &Ticket) -> Option<String> {
    let worker = before.claimed_by.as_deref()?;
    if after.claimed_by.is_some() {
        return None;
    }
    Some(released_claim_notice(worker, &after.slug, after.status))
}

/// The words of [`claim_released_by_edit_notice`], for callers that only see the ticket
/// after the edit and find the release in its claim history (HS2-0R7XCR).
pub fn released_claim_notice(worker: &str, slug: &str, status: Status) -> String {
    format!(
        "Released {worker}'s claim on {slug}: its status is {}, which is not active. Claim it again to resume work.",
        status_label(status)
    )
}

fn clear_claim_fields(ticket: &mut Ticket) {
    ticket.claimed_by = None;
    ticket.claim_lease_expires_at = None;
    ticket.claim_eta_at = None;
    ticket.worker_label = None;
    ticket.claim_host = None;
}

fn end_claim(ticket: &mut Ticket, now: &Timestamp) {
    if let Some(worker) = ticket.claimed_by.clone() {
        append_claim_event(ticket, ClaimEventKind::Release, &worker, now, None, None);
    }
    clear_claim_fields(ticket);
}

pub(crate) fn append_claim_event(
    ticket: &mut Ticket,
    kind: ClaimEventKind,
    worker: &str,
    at: &Timestamp,
    lease_expires_at: Option<Timestamp>,
    worker_label: Option<String>,
) {
    let mut entropy = DefaultHasher::new();
    ticket.id.hash(&mut entropy);
    ticket.claim_history.len().hash(&mut entropy);
    worker.hash(&mut entropy);
    (kind as u8).hash(&mut entropy);
    at.as_str().hash(&mut entropy);
    let timestamp_ms = at
        .instant()
        .map(|instant| instant.unix_timestamp_nanos().max(0) as u64 / 1_000_000)
        .unwrap_or_default();
    // HS2-DQJPW0: a claim or renewal names the host whose worker holds it, so another server
    // reading the synced store can tell remote work from its own.
    let host = crate::claim_host::local_host_id();
    if matches!(kind, ClaimEventKind::Claim | ClaimEventKind::Renew) {
        ticket.claim_host.clone_from(&host);
    }
    ticket.claim_history.push(ClaimEvent {
        id: Ulid::from_parts(timestamp_ms, entropy.finish() as u128),
        kind,
        worker: worker.to_string(),
        at: at.clone(),
        lease_expires_at,
        // A claim or renewal records the holder's estimate as of that moment (HS2-DQQ0AX).
        eta_at: match kind {
            ClaimEventKind::Claim | ClaimEventKind::Renew => ticket.claim_eta_at.clone(),
            ClaimEventKind::Release => None,
        },
        worker_label,
        host,
        reason: None,
        holder: None,
    });
}

/// Attribute the activity note a mutation just appended to its actor (HS2-32QDZ3).
fn stamp_last_note_actor(ticket: &mut Ticket, actor: Option<&hotsheet_model::NoteActor>) {
    if let (Some(actor), Some(note)) = (actor, ticket.notes.last_mut()) {
        note.actor = Some(actor.clone());
    }
}

fn append_status_transition(ticket: &mut Ticket, from: Status, to: Status, now: &Timestamp) {
    let mut entropy = DefaultHasher::new();
    ticket.id.hash(&mut entropy);
    ticket.notes.len().hash(&mut entropy);
    (from as u8).hash(&mut entropy);
    (to as u8).hash(&mut entropy);
    now.as_str().hash(&mut entropy);
    let timestamp_ms = now
        .instant()
        .map(|instant| instant.unix_timestamp_nanos().max(0) as u64 / 1_000_000)
        .unwrap_or_default();
    ticket.notes.push(Note {
        id: Ulid::from_parts(timestamp_ms, entropy.finish() as u128),
        kind: NoteKind::Activity,
        created_at: now.clone(),
        edited_at: now.clone(),
        summary: Some(status_label(to).to_string()),
        confidence: None,
        feedback_for: None,
        kind_explicit: false,
        feedback_request: false,
        response_to: None,
        ai_feedback: None,
        human_edited: false,
        actor: None,
        text: format!(
            "Status changed from {} to {}",
            status_label(from),
            status_label(to)
        ),
    });
}

fn started_phase_label(phase: Option<StartedPhase>) -> &'static str {
    match phase {
        Some(StartedPhase::Analyzing) => "Analyzing",
        Some(StartedPhase::Planning) => "Planning",
        Some(StartedPhase::Working) => "Working",
        Some(StartedPhase::InitialTesting) => "Initial testing",
        Some(StartedPhase::Integrating) => "Integrating",
        Some(StartedPhase::FinalTesting) => "Final testing",
        None => "Unspecified",
    }
}

fn append_started_phase_transition(
    ticket: &mut Ticket,
    from: Option<StartedPhase>,
    now: &Timestamp,
) {
    let to = ticket.started_phase;
    let mut entropy = DefaultHasher::new();
    ticket.id.hash(&mut entropy);
    ticket.notes.len().hash(&mut entropy);
    "started_phase".hash(&mut entropy);
    started_phase_label(from).hash(&mut entropy);
    started_phase_label(to).hash(&mut entropy);
    now.as_str().hash(&mut entropy);
    let timestamp_ms = now
        .instant()
        .map(|instant| instant.unix_timestamp_nanos().max(0) as u64 / 1_000_000)
        .unwrap_or_default();
    ticket.notes.push(Note {
        id: Ulid::from_parts(timestamp_ms, entropy.finish() as u128),
        kind: NoteKind::Activity,
        created_at: now.clone(),
        edited_at: now.clone(),
        summary: Some(started_phase_label(to).to_string()),
        confidence: None,
        feedback_for: None,
        kind_explicit: false,
        feedback_request: false,
        response_to: None,
        ai_feedback: None,
        human_edited: false,
        actor: None,
        text: format!(
            "Started phase changed from {} to {}",
            started_phase_label(from),
            started_phase_label(to)
        ),
    });
}

/// Prepare the single ticket mutation used by an atomic Not Working provider
/// operation. Persistence and evidence payload staging remain provider-owned.
pub fn prepare_not_working(
    ticket: &mut Ticket,
    now: Timestamp,
    note: Option<(Ulid, String)>,
    has_evidence: bool,
    reporter: Option<&str>,
) -> Result<(), OpError> {
    if !matches!(
        ticket.status,
        Status::Completed | Status::Verified | Status::Archive
    ) {
        return Err(OpError::NotWorkingRequiresCompleted(ticket.status));
    }
    let note = note.and_then(|(id, text)| {
        let text = text.trim().to_string();
        (!text.is_empty()).then_some((id, text))
    });
    if note.is_none() && !has_evidence {
        return Err(OpError::EmptyNotWorkingReport);
    }
    let summary = note
        .as_ref()
        .map(|(_, text)| summarize_not_working(text))
        .unwrap_or_else(|| "Evidence attached for review.".into());
    let mut entropy = DefaultHasher::new();
    ticket.id.hash(&mut entropy);
    ticket.notes.len().hash(&mut entropy);
    "not-working-report".hash(&mut entropy);
    now.as_str().hash(&mut entropy);
    let timestamp_ms = now
        .instant()
        .map(|instant| instant.unix_timestamp_nanos().max(0) as u64 / 1_000_000)
        .unwrap_or_default();
    ticket.notes.push(Note {
        id: Ulid::from_parts(timestamp_ms, entropy.finish() as u128),
        kind: NoteKind::Activity,
        created_at: now.clone(),
        edited_at: now.clone(),
        summary: Some(NOT_WORKING_SUMMARY.into()),
        confidence: None,
        feedback_for: None,
        kind_explicit: false,
        feedback_request: false,
        response_to: None,
        ai_feedback: None,
        human_edited: false,
        actor: None,
        text: reporter
            .filter(|value| !value.trim().is_empty())
            .map(|value| format!("{} reported as not working\n{summary}", value.trim()))
            .unwrap_or_else(|| format!("Reported as not working\n{summary}")),
    });
    if let Some((id, text)) = note {
        ticket.notes.push(Note {
            id,
            kind: NoteKind::Regular,
            created_at: now.clone(),
            edited_at: now.clone(),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            ai_feedback: None,
            response_to: None,
            human_edited: false,
            actor: None,
            text: format!("Not working: {text}"),
        });
    }
    ticket.status = Status::NotStarted;
    ticket.started_phase = None;
    ticket.up_next = true;
    ticket.completed_at = None;
    ticket.verified_at = None;
    end_claim(ticket, &now);
    ticket.close_reason = None;
    ticket.closed_at = None;
    ticket.duplicate_of = None;
    ticket.updated_at = now;
    Ok(())
}

const NOT_WORKING_SUMMARY: &str = "Reported as not working";

fn summarize_not_working(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = compact.chars();
    let summary = chars.by_ref().take(140).collect::<String>();
    if chars.next().is_some() {
        format!("{}…", summary.trim_end())
    } else {
        summary
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::NotStarted => "Not Started",
        Status::Started => "Started",
        Status::Completed => "Completed",
        Status::Verified => "Verified",
        Status::Backlog => "Backlog",
        Status::Archive => "Archive",
        Status::Deleted => "Deleted",
        Status::Moved => "Moved",
    }
}

fn status_from_label(label: &str) -> Option<Status> {
    [
        Status::NotStarted,
        Status::Started,
        Status::Completed,
        Status::Verified,
        Status::Backlog,
        Status::Archive,
        Status::Deleted,
        Status::Moved,
    ]
    .into_iter()
    .find(|status| status_label(*status) == label)
}

/// A canonical completion receipt projects only through its own terminal cycle.
pub(crate) fn completion_transition(ticket: &Ticket) -> Option<Ulid> {
    for note in ticket
        .notes
        .iter()
        .rev()
        .filter(|note| note.kind == NoteKind::Activity)
    {
        let Some((_, label)) = note
            .text
            .strip_prefix("Status changed from ")
            .and_then(|transition| transition.split_once(" to "))
        else {
            continue;
        };
        match status_from_label(label) {
            Some(Status::Completed) => return Some(note.id),
            Some(Status::Verified) | None => {}
            Some(_) => return None,
        }
    }
    None
}

/// The most recent recorded move into Trash: when it happened and the status it left.
/// Transition notes are timeline history, so this survives later edits to the ticket.
fn latest_deletion(ticket: &Ticket) -> Option<(&Timestamp, Option<Status>)> {
    ticket.notes.iter().rev().find_map(|note| {
        if note.kind != NoteKind::Activity {
            return None;
        }
        let from = note
            .text
            .strip_prefix("Status changed from ")?
            .strip_suffix(" to Deleted")?;
        Some((&note.created_at, status_from_label(from)))
    })
}

/// When a Trash ticket was deleted: its latest recorded deletion, else its last update
/// (legacy or hand-edited files without a transition note).
pub fn deleted_since(ticket: &Ticket) -> &Timestamp {
    latest_deletion(ticket).map_or(&ticket.updated_at, |(at, _)| at)
}

/// Restore a Trash ticket to the status it held before deletion (HS2-MWDR19). Tickets
/// whose prior status is unknown, or was itself a hidden lifecycle state, return to
/// `not_started`. The restore is an ordinary status transition, so it is recorded.
pub fn restore(store: &FsStore, id: &Ulid, now: Timestamp) -> Result<Ticket, OpError> {
    let ticket = store.read_ticket(id)?;
    if ticket.status != Status::Deleted {
        return Err(OpError::NotInTrash(ticket.status));
    }
    let previous = latest_deletion(&ticket)
        .and_then(|(_, from)| from)
        .filter(|status| !matches!(status, Status::Deleted | Status::Moved))
        .unwrap_or(Status::NotStarted);
    Ok(update(
        store,
        id,
        now,
        TicketPatch {
            status: Some(previous),
            ..Default::default()
        },
    )?)
}

/// The Trash tickets a purge at `now` with `retention_days` would remove, without removing
/// them: the same selection [`purge_trash`] uses, so a settings preview can say how many
/// tickets a shorter retention would purge (HS2-KPD942).
pub fn trash_due_for_purge(
    store: &FsStore,
    now: &Timestamp,
    retention_days: i64,
) -> Result<Vec<Ticket>, OpError> {
    let Some(cutoff) = now.plus_minutes(-retention_days * 24 * 60).instant() else {
        return Ok(Vec::new());
    };
    Ok(store
        .list_tickets()?
        .into_iter()
        .filter(|ticket| {
            ticket.status == Status::Deleted
                && deleted_since(ticket)
                    .instant()
                    .is_some_and(|deleted| deleted <= cutoff)
        })
        .collect())
}

/// Trash retention before automatic purge (HS2-MWDR19).
pub const TRASH_RETENTION_DAYS: i64 = crate::DEFAULT_TRASH_CLEANUP_DAYS as i64;

/// Permanently remove Trash tickets deleted more than `retention_days` before `now`,
/// with their attachments, in one bounded deletion commit. Pending content is saved to
/// Git before removal. A ticket whose deletion time cannot be parsed is kept.
pub fn purge_trash(
    store: &FsStore,
    now: &Timestamp,
    retention_days: i64,
) -> Result<Vec<Ticket>, OpError> {
    // Deletion itself must be rejected before any file is removed from a stale
    // checkout; guarding the later autocommit would be too late (HS2-RFJ1GN).
    store.with_ticket_transaction(|| purge_trash_locked(store, now, retention_days))
}

fn purge_trash_locked(
    store: &FsStore,
    now: &Timestamp,
    retention_days: i64,
) -> Result<Vec<Ticket>, OpError> {
    let candidates = trash_due_for_purge(store, now, retention_days)?;
    let Some(first) = candidates.first() else {
        return Ok(candidates);
    };
    guard_ordinary_retirement(store, first)?;

    let mut paths = Vec::new();
    let mut targets = Vec::new();
    for ticket in &candidates {
        let file = store.ticket_path(&ticket.id);
        let attachments = store.attachment_dir(&ticket.id);
        paths.push(file.clone());
        let attachments = attachments.exists().then_some(attachments);
        paths.extend(attachments.iter().cloned());
        targets.push((file, attachments));
    }
    store.preserve_trash_history(&paths)?;
    for (file, attachments) in targets {
        std::fs::remove_file(file).map_err(StoreError::from)?;
        if let Some(attachments) = attachments {
            std::fs::remove_dir_all(attachments).map_err(StoreError::from)?;
        }
    }
    let count = candidates.len();
    let noun = if count == 1 { "ticket" } else { "tickets" };
    store.autocommit_paths(
        &format!("Purge {count} {noun} from Trash after {retention_days} days"),
        &paths,
    )?;
    Ok(candidates)
}

/// Append a note to a ticket. The caller mints the note id (a timestamp-ordered
/// ULID, `docs/02` §2.6) and passes the wall clock as `now`.
pub fn add_note(
    store: &FsStore,
    id: &Ulid,
    note_id: Ulid,
    now: Timestamp,
    kind: NoteKind,
    text: String,
) -> Result<Ticket, StoreError> {
    add_note_with_summary(store, id, note_id, now, kind, None, text)
}

/// Append a note with an optional concise timeline headline. Whitespace is collapsed
/// so summaries remain a single plain-text line regardless of the calling surface.
pub fn add_note_with_summary(
    store: &FsStore,
    id: &Ulid,
    note_id: Ulid,
    now: Timestamp,
    kind: NoteKind,
    summary: Option<String>,
    text: String,
) -> Result<Ticket, StoreError> {
    add_note_with_metadata(
        store,
        id,
        note_id,
        now,
        kind,
        NoteMetadataInput {
            kind_explicit: false,
            human_edited: false,
            summary,
            confidence: None,
            actor: None,
            ai_feedback: None,
            response_to: None,
        },
        text,
    )
}

/// Optional per-note metadata attached on append. The headline, completion
/// confidence, authorship, and human edit history are stored as note-marker
/// tokens (`docs/17` §17.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteMetadataInput {
    /// Whether the caller explicitly selected this kind rather than defaulting it.
    pub kind_explicit: bool,
    pub summary: Option<String>,
    pub confidence: Option<Confidence>,
    /// The note's author (HS2-32QDZ3); absent for an unspecified caller.
    pub actor: Option<hotsheet_model::NoteActor>,
    /// Preserved structured rating during provider copy/import.
    pub ai_feedback: Option<hotsheet_model::AiFeedback>,
    /// Preserve a source note's human edit history during provider copy.
    pub human_edited: bool,
    /// Request note answered by this new note, if any.
    pub response_to: Option<String>,
}

/// Append a note with optional metadata (see [`NoteMetadataInput`]).
pub fn add_note_with_metadata(
    store: &FsStore,
    id: &Ulid,
    note_id: Ulid,
    now: Timestamp,
    kind: NoteKind,
    metadata: NoteMetadataInput,
    text: String,
) -> Result<Ticket, StoreError> {
    store.with_ticket_transaction(|| {
        let mut t = store.read_ticket(id)?;
        let text = canonicalize_attachment_id_references(store, &t, &text);
        let kind = if metadata.ai_feedback.is_some() {
            kind
        } else {
            Note::infer_kind(kind, metadata.kind_explicit, &text)
        };
        let response_to = metadata
            .response_to
            .as_deref()
            .map(|id| {
                Ulid::from_string(id).map_err(|_| {
                    StoreError::InvalidFeedbackResponse(
                        "response_to must be a feedback request ULID",
                    )
                })
            })
            .transpose()?;
        if let Some(request_id) = response_to {
            // Answerable targets are exactly the notes reads present as requests, including a
            // legacy implicit marker note; an explicit Regular note never is (HS2-VBFSZJ).
            if kind != NoteKind::Regular
                || !t
                    .notes
                    .iter()
                    .any(|note| note.id == request_id && note.is_feedback_needed_request())
            {
                return Err(StoreError::InvalidFeedbackResponse(
                    "response_to must name a feedback request on this ticket",
                ));
            }
        }
        t.notes.push(Note {
            id: note_id,
            kind,
            created_at: now.clone(),
            edited_at: now.clone(),
            summary: metadata.summary.and_then(|value| {
                let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
                (!value.is_empty()).then_some(value)
            }),
            confidence: metadata.confidence,
            feedback_for: metadata
                .ai_feedback
                .as_ref()
                .and_then(|feedback| feedback.target.strip_prefix("note:"))
                .and_then(|id| Ulid::from_string(id).ok())
                .or_else(|| Note::feedback_parent_from_text(&text)),
            kind_explicit: metadata.kind_explicit,
            feedback_request: kind == NoteKind::FeedbackNeeded,
            response_to,
            ai_feedback: metadata.ai_feedback,
            human_edited: metadata.human_edited,
            actor: metadata.actor,
            text,
        });
        t.updated_at = now;
        store.write_ticket_committing(&t)?;
        Ok(t)
    })
}

/// Publish a reviewed worker handoff note and release its exact live claim in one
/// ticket transaction (HS2-NNSWDS). An intervening note, renewal, claim attempt,
/// or expired deadline refuses publication; the mailbox transition follows this
/// durable mutation and may be retried independently after a process interruption.
pub struct HandoffPublication<'a> {
    pub note_id: Ulid,
    pub now: Timestamp,
    pub worker: &'a str,
    pub claim_attempt: &'a Ulid,
    pub reviewed_updated_at: &'a Timestamp,
    pub text: String,
}

pub fn publish_handoff_note(
    store: &FsStore,
    id: &Ulid,
    publication: HandoffPublication<'_>,
) -> Result<Ticket, OpError> {
    let HandoffPublication {
        note_id,
        now,
        worker,
        claim_attempt,
        reviewed_updated_at,
        text,
    } = publication;
    store.with_ticket_transaction(|| {
        let mut ticket = store.read_ticket(id)?;
        if ticket.updated_at != *reviewed_updated_at {
            return Err(OpError::StaleHandoff(
                "ticket notes or claim changed; reread and rerun preflight",
            ));
        }
        let attempt = exact_live_claim_attempt(store, &ticket, worker, &now).map_err(|error| {
            if let OpError::ClaimUnavailable { reason, .. } = error {
                OpError::StaleHandoff(reason)
            } else {
                error
            }
        })?;
        if attempt != Some(*claim_attempt) {
            return Err(OpError::StaleHandoff(
                "exact live claim attempt or deadline changed; renew and rerun preflight",
            ));
        }
        if ticket.started_phase != Some(StartedPhase::InitialTesting) {
            return Err(OpError::StaleHandoff(
                "worker handoff requires the recorded initial_testing phase",
            ));
        }
        ticket.notes.push(Note {
            id: note_id,
            kind: NoteKind::Regular,
            kind_explicit: true,
            created_at: now.clone(),
            edited_at: now.clone(),
            summary: None,
            confidence: None,
            feedback_for: None,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: Some(hotsheet_model::NoteActor {
                role: hotsheet_model::AttachmentActorRole::Ai,
                id: Some(worker.to_owned()),
                on_behalf_of: None,
            }),
            text,
        });
        end_claim(&mut ticket, &now);
        ticket.updated_at = now;
        store.write_ticket_committing(&ticket)?;
        Ok(ticket)
    })
}

/// Write one rating per rater and target. Repeated feedback revises the original
/// note, preserving its id and creation time for source-key deduplication.
pub fn rate_ai_content(
    store: &FsStore,
    ticket_id: &Ulid,
    now: Timestamp,
    target: &str,
    rating: Option<hotsheet_model::AiFeedbackRating>,
    explanation: Option<String>,
    actor: Option<hotsheet_model::NoteActor>,
) -> Result<Ticket, StoreError> {
    rate_ai_content_if(
        store,
        ticket_id,
        now,
        AiContentRating {
            target,
            rating,
            explanation,
            actor,
        },
        |_| Ok(()),
    )
}

/// One [`rate_ai_content_if`] rating: the rated target, the rating (`None` withdraws
/// it), an optional explanation, and the stable rater.
pub struct AiContentRating<'a> {
    pub target: &'a str,
    pub rating: Option<hotsheet_model::AiFeedbackRating>,
    pub explanation: Option<String>,
    pub actor: Option<hotsheet_model::NoteActor>,
}

/// [`rate_ai_content`], gated on `precondition` seeing the ticket as read inside the
/// ticket transaction, as [`update_if`] is (HS2-W3JD5K). A failed precondition writes
/// nothing.
pub fn rate_ai_content_if<E: From<StoreError>>(
    store: &FsStore,
    ticket_id: &Ulid,
    now: Timestamp,
    request: AiContentRating<'_>,
    precondition: impl FnOnce(&Ticket) -> Result<(), E>,
) -> Result<Ticket, E> {
    let AiContentRating {
        target,
        rating,
        explanation,
        actor,
    } = request;
    if actor
        .as_ref()
        .and_then(|actor| actor.id.as_deref())
        .is_none_or(str::is_empty)
    {
        return Err(StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "AI feedback requires a stable rater id",
        ))
        .into());
    }
    let valid_target = ["note:", "activity:", "conversation:"]
        .iter()
        .any(|prefix| {
            target
                .strip_prefix(prefix)
                .is_some_and(|id| !id.is_empty() && !id.chars().any(char::is_whitespace))
        });
    if !valid_target {
        return Err(StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "AI feedback target must be a non-empty note, activity, or conversation id",
        ))
        .into());
    }
    store.with_ticket_transaction(|| {
        let mut ticket = store.read_ticket(ticket_id)?;
        precondition(&ticket)?;
        // HS2-HB31Z3: a note rating names a live note on this ticket (deleting a note
        // removes its ratings). Withdrawal is unaffected; activity and conversation ids
        // live outside the ticket and keep shape-only validation.
        if rating.is_some()
            && let Some(note_id) = target.strip_prefix("note:")
            && !Ulid::from_string(note_id)
                .is_ok_and(|id| ticket.notes.iter().any(|note| note.id == id))
        {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "AI feedback note target must name a note on this ticket",
            ))
            .into());
        }
        let previous = ticket.notes.iter_mut().rev().find(|note| {
            note.ai_feedback_value()
                .is_some_and(|feedback| feedback.target == target)
                && note.actor.as_ref() == actor.as_ref()
        });
        if previous.is_none() && rating.is_none() {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot withdraw a rating that does not exist",
            ))
            .into());
        }
        let detail = explanation
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let feedback = hotsheet_model::AiFeedback {
            target: target.to_owned(),
            rating,
            explanation: detail.clone(),
        };
        let label = match rating {
            Some(hotsheet_model::AiFeedbackRating::Helpful) => {
                "Helpful — keep suggestions like this."
            }
            Some(hotsheet_model::AiFeedbackRating::NotHelpful) => {
                "Not helpful — stop suggestions like this."
            }
            None => "Withdrawn.",
        };
        let text = [
            format!("AI feedback for {target}: {label}"),
            detail.unwrap_or_default(),
        ]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
        if let Some(note) = previous {
            note.ai_feedback = Some(feedback);
            note.feedback_for = target
                .strip_prefix("note:")
                .and_then(|id| Ulid::from_string(id).ok());
            note.text = text;
            note.edited_at = now.clone();
        } else {
            ticket.notes.push(Note {
                id: Ulid::new(),
                kind: NoteKind::Regular,
                created_at: now.clone(),
                edited_at: now.clone(),
                summary: None,
                confidence: None,
                feedback_for: target
                    .strip_prefix("note:")
                    .and_then(|id| Ulid::from_string(id).ok()),
                kind_explicit: false,
                feedback_request: false,
                response_to: None,
                ai_feedback: Some(feedback),
                human_edited: false,
                actor,
                text,
            });
        }
        ticket.updated_at = now;
        store.write_ticket_committing(&ticket)?;
        Ok(ticket)
    })
}

/// The ticket's current completion confidence (HS2-DWTJ43), derived at read time and
/// never stored in frontmatter (`docs/02` §2.6).
///
/// Only a `completed`/`verified` ticket has one. It is the newest note carrying a
/// `confidence` score written in the current completion cycle: after the most recent
/// reopen (an automatic transition into Not Started/Started, or a Not Working report).
/// Bounding by the reopen rather than by the completion transition itself keeps a
/// completing note that a surface appended just before flipping the status, while an
/// old score never survives a reopen unless the next completion reports a new one.
pub fn latest_confidence(ticket: &Ticket) -> Option<Confidence> {
    latest_confidence_of_notes(ticket.status, &ticket.notes)
}

/// [`latest_confidence`] over a status and note list, for callers holding a wire ticket.
pub fn latest_confidence_of_notes(status: Status, notes: &[Note]) -> Option<Confidence> {
    if !matches!(status, Status::Completed | Status::Verified) {
        return None;
    }
    let reopened = notes
        .iter()
        .filter(|note| note_reopens_ticket(note))
        .max_by(|a, b| chronological_note_cmp(a, b));
    notes
        .iter()
        .filter(|note| note.confidence.is_some())
        .filter(|note| {
            reopened.is_none_or(|reopen| {
                chronological_note_cmp(note, reopen) == std::cmp::Ordering::Greater
            })
        })
        .max_by(|a, b| chronological_note_cmp(a, b))
        .and_then(|note| note.confidence)
}

fn chronological_note_cmp(a: &Note, b: &Note) -> std::cmp::Ordering {
    a.created_at
        .chronological_cmp(&b.created_at)
        .unwrap_or_else(|| a.created_at.as_str().cmp(b.created_at.as_str()))
        .then(a.id.cmp(&b.id))
}

/// The target status of an automatic status-transition activity note, if it is one.
pub(crate) fn transition_target(note: &Note) -> Option<Status> {
    status_transition_labels(note).and_then(|(_, to)| status_from_label(to))
}

pub(crate) fn recorded_status_transition(note: &Note) -> Option<(Status, Status)> {
    let (from, to) = status_transition_labels(note)?;
    Some((status_from_label(from)?, status_from_label(to)?))
}

fn status_transition_labels(note: &Note) -> Option<(&str, &str)> {
    if note.kind != NoteKind::Activity {
        return None;
    }
    note.text
        .lines()
        .next()?
        .strip_prefix("Status changed from ")?
        .rsplit_once(" to ")
}

/// Whether an automatic activity note records the ticket returning to active work.
pub(crate) fn note_reopens_ticket(note: &Note) -> bool {
    if note.kind != NoteKind::Activity {
        return false;
    }
    if note.summary.as_deref() == Some(NOT_WORKING_SUMMARY) {
        return true;
    }
    note.text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("Status changed from "))
        .and_then(|rest| rest.rsplit_once(" to "))
        .is_some_and(|(_, to)| {
            to == status_label(Status::NotStarted) || to == status_label(Status::Started)
        })
}

/// Edit an existing note without changing its creation time.
pub fn edit_note(
    store: &FsStore,
    ticket_id: &Ulid,
    note_id: &Ulid,
    now: Timestamp,
    text: String,
) -> Result<Ticket, StoreError> {
    edit_note_with_metadata(
        store,
        ticket_id,
        note_id,
        now,
        NoteEditInput {
            kind: None,
            text: Some(text),
            summary: None,
            confidence: None,
            actor: None,
            allow_feedback_prompt_edit: false,
            response_to: None,
        },
    )
}

/// What an edit changes on an existing note (HS2-CY4CWC). Each absent field is left
/// unchanged, so correcting or clearing a confidence score does not resend the text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteEditInput {
    /// Intentional kind correction; never inferred from replacement prose.
    pub kind: Option<NoteKind>,
    /// Replacement Markdown text.
    pub text: Option<String>,
    /// `Some(Some(summary))` sets the timeline headline; `Some(None)` clears it.
    pub summary: Option<Option<String>>,
    /// `Some(Some(score))` sets the completion confidence; `Some(None)` clears it.
    pub confidence: Option<Option<Confidence>>,
    /// Actor making this edit; only an explicit human actor can mark AI text edited.
    pub actor: Option<hotsheet_model::NoteActor>,
    /// The human explicitly chose to edit an AI `feedback_needed` prompt (HS2-ZXGEFE). Without
    /// it such an edit is refused, so a reply typed into the wrong field can never overwrite the
    /// prompt (HS2-MB2Q10).
    pub allow_feedback_prompt_edit: bool,
    /// Link an existing note as the answer to a feedback request (HS2-J4G9GB):
    /// `Some(Some(request_id))` links or relinks, `Some(None)` unlinks, absent leaves it.
    pub response_to: Option<Option<String>>,
}

impl NoteEditInput {
    /// Whether the edit changes nothing.
    pub fn is_empty(&self) -> bool {
        self.text.is_none()
            && self.summary.is_none()
            && self.confidence.is_none()
            && self.kind.is_none()
            && self.response_to.is_none()
    }
}

/// Parse and validate an existing-note response link before the edit applies (HS2-J4G9GB).
///
/// The target obeys the append rule (a request reads present, never an explicit Regular
/// note), and additionally must be a different note created before the response, so a
/// link can only close a request the note could have answered. The responding note must
/// read as Regular after `kind_override`, a kind correction in the same edit: a legacy
/// implicit request or an AI thumbs rating never answers a request.
pub fn validate_note_response_link(
    ticket: &Ticket,
    note_id: &Ulid,
    kind_override: Option<NoteKind>,
    request_id: &str,
) -> Result<Ulid, StoreError> {
    let request_id = Ulid::from_string(request_id).map_err(|_| {
        StoreError::InvalidFeedbackResponse("response_to must be a feedback request ULID")
    })?;
    let Some(response) = ticket.notes.iter().find(|note| &note.id == note_id) else {
        return Err(StoreError::InvalidFeedbackResponse(
            "response_to requires a note on this ticket",
        ));
    };
    let resulting_kind = kind_override
        .unwrap_or_else(|| Note::infer_kind(response.kind, response.kind_explicit, &response.text));
    if resulting_kind != NoteKind::Regular || response.is_ai_thumbs_feedback() {
        return Err(StoreError::InvalidFeedbackResponse(
            "response_to requires a regular note",
        ));
    }
    let Some(request) = ticket
        .notes
        .iter()
        .find(|note| note.id == request_id && note.is_feedback_needed_request())
    else {
        return Err(StoreError::InvalidFeedbackResponse(
            "response_to must name a feedback request on this ticket",
        ));
    };
    let earlier = request
        .created_at
        .chronological_cmp(&response.created_at)
        .unwrap_or_else(|| {
            request
                .created_at
                .as_str()
                .cmp(response.created_at.as_str())
        })
        .then(request.id.cmp(&response.id))
        .is_lt();
    if request.id == response.id || !earlier {
        return Err(StoreError::InvalidFeedbackResponse(
            "response_to must name an earlier feedback request",
        ));
    }
    Ok(request_id)
}

/// Refuse a correction that would discard a persisted note during serialization.
pub fn validate_note_kind_edit(kind: Option<NoteKind>) -> Result<(), StoreError> {
    if kind == Some(NoteKind::FeedbackDraft) {
        Err(StoreError::InvalidNoteKindEdit)
    } else {
        Ok(())
    }
}

/// Edit an existing note's text and/or completion confidence without changing its
/// creation time. `latest_confidence` is derived at read time, so it follows the edit.
pub fn edit_note_with_metadata(
    store: &FsStore,
    ticket_id: &Ulid,
    note_id: &Ulid,
    now: Timestamp,
    edit: NoteEditInput,
) -> Result<Ticket, StoreError> {
    validate_note_kind_edit(edit.kind)?;
    store.with_ticket_transaction(|| {
        let mut ticket = store.read_ticket(ticket_id)?;
        let text = edit
            .text
            .map(|text| canonicalize_attachment_id_references(store, &ticket, &text));
        // HS2-J4G9GB: validate a response link against the ticket before borrowing the note.
        // A missing note falls through to the NotFound below.
        let exists = ticket.notes.iter().any(|note| &note.id == note_id);
        let response_change = match edit.response_to.as_ref() {
            Some(Some(request_id)) if exists => Some(Some(validate_note_response_link(
                &ticket, note_id, edit.kind, request_id,
            )?)),
            Some(None) => Some(None),
            _ => None,
        };
        let note = ticket
            .notes
            .iter_mut()
            .find(|note| &note.id == note_id)
            .ok_or_else(|| {
                StoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("note {note_id}"),
                ))
            })?;
        if text.as_ref().is_some_and(|text| *text != note.text) {
            let human_editor = edit
                .actor
                .as_ref()
                .is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Human);
            let ai_prompt = note
                .actor
                .as_ref()
                .is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Ai);
            if human_editor
                && ai_prompt
                && note.kind == NoteKind::FeedbackNeeded
                && !edit.allow_feedback_prompt_edit
            {
                return Err(StoreError::FeedbackNoteEdit(note_id.to_string()));
            }
        }
        let kind_change = edit
            .kind
            .filter(|kind| {
                *kind != note.kind
                    || !note.kind_explicit
                    || note.feedback_request != (*kind == NoteKind::FeedbackNeeded)
            })
            .map(|kind| {
                let previous = note.kind;
                note.kind = kind;
                note.kind_explicit = true;
                note.feedback_request = kind == NoteKind::FeedbackNeeded;
                (previous, kind)
            });
        // Re-linking the same request (or unlinking an unlinked note) changes nothing.
        let response_change = response_change.filter(|link| *link != note.response_to);
        if kind_change.is_none()
            && text.is_none()
            && edit.summary.is_none()
            && edit.confidence.is_none()
            && response_change.is_none()
        {
            return Ok(ticket);
        }
        // HS2-5E8Y9R: a reviewed repair of AI-authored metadata has the same durable
        // human provenance as a text repair, while the original actor remains intact.
        if (kind_change.is_some()
            || response_change.is_some()
            || edit
                .summary
                .as_ref()
                .is_some_and(|summary| summary != &note.summary)
            || edit
                .confidence
                .is_some_and(|confidence| confidence != note.confidence))
            && edit
                .actor
                .as_ref()
                .is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Human)
            && note
                .actor
                .as_ref()
                .is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Ai)
        {
            note.human_edited = true;
        }
        if let Some(text) = text {
            let legacy_distillation =
                note.actor.is_none() && note.text.contains("hotsheet:activity-distillation:v1:");
            if text != note.text
                && edit
                    .actor
                    .as_ref()
                    .is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Human)
                && (note
                    .actor
                    .as_ref()
                    .is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Ai)
                    || note.text.contains("hotsheet:activity-distillation:v1:"))
            {
                note.human_edited = true;
            }
            if legacy_distillation && text != note.text {
                note.actor = Some(hotsheet_model::NoteActor {
                    role: hotsheet_model::AttachmentActorRole::Ai,
                    id: Some("hotsheet".into()),
                    on_behalf_of: None,
                });
            }
            note.text = text;
        }
        if let Some(confidence) = edit.confidence {
            note.confidence = confidence;
        }
        if let Some(summary) = edit.summary {
            note.summary = summary;
        }
        if let Some(link) = response_change {
            note.response_to = link;
        }
        note.edited_at = now.clone();
        if let Some((previous, kind)) = kind_change {
            ticket.notes.push(Note {
                id: Ulid::new(),
                kind: NoteKind::Activity,
                kind_explicit: true,
                created_at: now.clone(),
                edited_at: now.clone(),
                summary: Some("Corrected note kind".into()),
                confidence: None,
                feedback_for: None,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: edit.actor,
                text: format!("Note {note_id}: kind {previous:?} to {kind:?} (HS2-CV5NMC)."),
            });
        }
        ticket.updated_at = now;
        store.write_ticket_committing(&ticket)?;
        Ok(ticket)
    })
}

/// Replace unambiguous bare attachment ULIDs in prose with the filename references that
/// Markdown clients can render. Durable ids remain untouched inside inline/fenced code and
/// URL/path-like text, where an author may be documenting the storage identity itself.
///
/// The current ticket wins when a copied attachment id also exists elsewhere. An id found
/// only on multiple other tickets is ambiguous and is therefore left unchanged.
pub fn canonicalize_attachment_id_references(
    store: &FsStore,
    owner: &Ticket,
    text: &str,
) -> String {
    if !contains_prose_ulid(text) {
        return text.to_string();
    }

    let mut references: HashMap<String, Option<String>> = HashMap::new();
    if let Ok(listing) = store.list_tickets_resilient() {
        for ticket in listing.tickets {
            if ticket.id == owner.id {
                continue;
            }
            for attachment in ticket.attachments {
                let reference = Some(attachment_reference(
                    Some(&ticket.slug),
                    &attachment.filename,
                ));
                references
                    .entry(attachment.id.to_string())
                    .and_modify(|existing| *existing = None)
                    .or_insert(reference);
            }
        }
    }
    for attachment in &owner.attachments {
        references.insert(
            attachment.id.to_string(),
            Some(attachment_reference(None, &attachment.filename)),
        );
    }

    replace_prose_attachment_ids(text, &references)
}

/// Canonical note syntax for one attachment filename. Whitespace- or backtick-bearing filenames
/// use a CommonMark code span whose delimiter is longer than any backtick run in the filename.
pub fn attachment_reference(ticket: Option<&str>, filename: &str) -> String {
    let raw = format!(
        "attachment:{}{filename}",
        ticket.map(|slug| format!("[{slug}]")).unwrap_or_default()
    );
    if filename
        .chars()
        .any(|character| character.is_whitespace() || character == '`')
    {
        let delimiter = "`".repeat(longest_backtick_run(&raw) + 1);
        let padding = if raw.ends_with('`') { " " } else { "" };
        format!("{delimiter}{padding}{raw}{padding}{delimiter}")
    } else {
        raw
    }
}

fn longest_backtick_run(value: &str) -> usize {
    value
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0)
}

fn contains_prose_ulid(text: &str) -> bool {
    text.as_bytes().windows(26).any(is_ulid_bytes)
}

fn replace_prose_attachment_ids(
    text: &str,
    references: &HashMap<String, Option<String>>,
) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut index = 0;
    let mut inline_delimiter = 0;
    let mut fenced_code = false;
    let mut at_line_start = true;

    while index < bytes.len() {
        if at_line_start {
            let mut marker = index;
            while marker < bytes.len() && matches!(bytes[marker], b' ' | b'\t') {
                marker += 1;
            }
            if bytes.get(marker..marker + 3) == Some(b"```")
                || bytes.get(marker..marker + 3) == Some(b"~~~")
            {
                fenced_code = !fenced_code;
                at_line_start = false;
                index = marker + 3;
                continue;
            }
            at_line_start = false;
        }
        if bytes[index] == b'\n' {
            at_line_start = true;
            index += 1;
            continue;
        }
        if !fenced_code && bytes[index] == b'`' {
            let run = bytes[index..]
                .iter()
                .take_while(|byte| **byte == b'`')
                .count();
            if inline_delimiter == 0 {
                inline_delimiter = run;
            } else if inline_delimiter == run {
                inline_delimiter = 0;
            }
            index += run;
            continue;
        }
        if !fenced_code
            && inline_delimiter == 0
            && index + 26 <= bytes.len()
            && is_ulid_bytes(&bytes[index..index + 26])
            && prose_boundary_before(bytes, index)
            && prose_boundary_after(bytes, index + 26)
        {
            let id = &text[index..index + 26];
            if let Some(Some(reference)) = references.get(id) {
                let duplicate_prefix = format!("{reference} (");
                if text[..index].ends_with(&duplicate_prefix)
                    && bytes.get(index + 26) == Some(&b')')
                {
                    output.push_str(&text[cursor..index - 2]);
                    index += 27;
                    cursor = index;
                    continue;
                }
                output.push_str(&text[cursor..index]);
                output.push_str(reference);
                index += 26;
                cursor = index;
                continue;
            }
        }
        index += 1;
    }
    output.push_str(&text[cursor..]);
    output
}

fn is_ulid_bytes(candidate: &[u8]) -> bool {
    candidate.len() == 26
        && candidate.iter().all(|byte| {
            matches!(
                byte,
                b'0'..=b'9'
                    | b'A'..=b'H'
                    | b'J'..=b'N'
                    | b'P'..=b'T'
                    | b'V'..=b'Z'
            )
        })
}

fn prose_boundary_before(bytes: &[u8], index: usize) -> bool {
    index == 0
        || bytes[index - 1].is_ascii_whitespace()
        || matches!(bytes[index - 1], b'(' | b'[' | b'{' | b'"' | b'\'')
}

fn prose_boundary_after(bytes: &[u8], index: usize) -> bool {
    index == bytes.len()
        || bytes[index].is_ascii_whitespace()
        || matches!(
            bytes[index],
            b')' | b']' | b'}' | b',' | b'.' | b';' | b':' | b'!' | b'?' | b'"' | b'\''
        )
}

/// Return actionable warnings for `attachment:` references which do not resolve yet.
///
/// A reference is resolved against real attachment names, longest first. This deliberately
/// accepts trailing prose punctuation (for example `attachment:proof.png.`) without guessing
/// which filename characters are legal. Notes remain valid even when warnings are returned so
/// callers can attach the referenced payload immediately after creating the note.
pub fn attachment_reference_warnings(store: &FsStore, owner: &Ticket, text: &str) -> Vec<String> {
    attachment_reference_warnings_with(owner, text, |needle| resolve(store, needle))
}

/// The write-time warning for a note whose explicit `regular` kind suppresses an unquoted
/// `FEEDBACK NEEDED` line (HS2-C1CFSH). The note is still written: an explicit kind wins,
/// and some regular notes legitimately discuss the marker. Every append and edit path
/// (CLI, MCP, server; Markdown and provider tickets) returns this alongside its result so
/// an AI caller learns that no feedback request opened.
pub const SUPPRESSED_FEEDBACK_MARKER_WARNING: &str = "note kind is explicitly regular, so its unquoted FEEDBACK NEEDED line does not open a feedback request; to ask for feedback use note kind feedback_needed (CLI --note-kind feedback_needed, MCP note_kind \"feedback_needed\"; pass the note id with that kind to correct an existing note), or quote the line with > to keep a regular note";

/// [`SUPPRESSED_FEEDBACK_MARKER_WARNING`] when a note written with these properties carries
/// a marker its explicit regular kind suppresses.
pub fn suppressed_feedback_marker_warning(
    kind: NoteKind,
    kind_explicit: bool,
    responds: bool,
    text: &str,
) -> Option<String> {
    Note::explicit_kind_suppresses_feedback_marker(kind, kind_explicit, responds, text)
        .then(|| SUPPRESSED_FEEDBACK_MARKER_WARNING.to_string())
}

/// The write-time warning for an AI note that asks the maintainer a question (a `CHOICE`
/// group or a `FEEDBACK NEEDED` label in a heading, emphasis or before a colon) but is
/// stored as a regular note, so the ticket never shows Feedback Needed (HS2-4ZC8VT). The
/// note is written unchanged: the kind is never inferred from these shapes (HS2-RG6Z9H).
pub const UNFLAGGED_FEEDBACK_PROMPT_WARNING: &str = "note asks the maintainer a question (a CHOICE group or a FEEDBACK NEEDED label) but is stored as a regular note, so the ticket does not show Feedback Needed; if it waits on the maintainer, set note kind feedback_needed on this note (CLI --edit-note <note-id> --note-kind feedback_needed, MCP note_id with note_kind \"feedback_needed\"), otherwise quote the question with > or reword it";

/// The write-time warning for an AI feedback request that cites an internal id
/// (HS2-4ZC8VT). Note ids are never visible to users, so the request must stand on its own.
pub const FEEDBACK_REQUEST_CITES_ID_WARNING: &str = "feedback request cites an internal id (a ULID such as a note id), which users never see; restate every question and its options in this note as CHOICE N: <question> followed by a list, instead of pointing at another note";

/// Every feedback-authoring warning for a note written with these properties: the
/// HS2-C1CFSH suppressed marker for any author, plus the HS2-4ZC8VT unflagged prompt and
/// cited id for AI authors only, so human-authored notes keep their behavior.
pub fn note_feedback_warnings(
    kind: NoteKind,
    kind_explicit: bool,
    responds: bool,
    ai: bool,
    text: &str,
) -> Vec<String> {
    let mut warnings: Vec<String> =
        suppressed_feedback_marker_warning(kind, kind_explicit, responds, text)
            .into_iter()
            .collect();
    if Note::unflagged_feedback_prompt(kind, kind_explicit, responds, ai, text) {
        warnings.push(UNFLAGGED_FEEDBACK_PROMPT_WARNING.to_string());
    }
    if ai
        && Note::infer_kind(kind, kind_explicit, text) == NoteKind::FeedbackNeeded
        && Note::text_cites_internal_id(text)
    {
        warnings.push(FEEDBACK_REQUEST_CITES_ID_WARNING.to_string());
    }
    warnings
}

/// [`note_feedback_warnings`] for a stored note after an append or edit, so a text-only
/// edit warns too.
pub fn note_feedback_marker_warning(ticket: &Ticket, note_id: &Ulid) -> Vec<String> {
    let Some(note) = ticket.notes.iter().find(|note| note.id == *note_id) else {
        return Vec::new();
    };
    note_feedback_warnings(
        note.kind,
        note.kind_explicit,
        note.response_to.is_some(),
        note_actor_is_ai(note.actor.as_ref()),
        &note.text,
    )
}

/// Whether a stored note's author is an AI actor (HS2-4ZC8VT).
pub fn note_actor_is_ai(actor: Option<&hotsheet_model::NoteActor>) -> bool {
    actor.is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Ai)
}

/// [`attachment_reference_warnings`] resolving each `attachment:[TICKET-SLUG]` selector
/// through `resolve`, so a server with a store index avoids walking the store for every
/// cross-ticket reference (HS2-2MJCMV).
pub fn attachment_reference_warnings_with(
    owner: &Ticket,
    text: &str,
    resolve: impl Fn(&str) -> Result<Option<Ticket>, StoreError>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut seen = HashSet::new();
    for (start, _) in text.match_indices("attachment:") {
        let suffix = &text[start..];
        let mut tail = &suffix["attachment:".len()..];
        let code_delimiter_len = text[..start]
            .bytes()
            .rev()
            .take_while(|byte| *byte == b'`')
            .count();
        let mut target = owner.clone();
        let mut ticket_label = owner.slug.clone();
        if let Some(after_open) = tail.strip_prefix('[') {
            let Some(close) = after_open.find(']') else {
                let warning = "attachment reference has an unclosed ticket selector; use attachment:[TICKET-SLUG]filename".to_string();
                if seen.insert(warning.clone()) {
                    warnings.push(warning);
                }
                continue;
            };
            ticket_label = after_open[..close].trim().to_string();
            tail = &after_open[close + 1..];
            let Some(resolved) = resolve(&ticket_label).ok().flatten() else {
                let warning = format!(
                    "attachment reference targets missing ticket '{ticket_label}'; correct the ticket slug or create the ticket"
                );
                if seen.insert(warning.clone()) {
                    warnings.push(warning);
                }
                continue;
            };
            target = resolved;
        }
        let matched = target
            .attachments
            .iter()
            .map(|attachment| attachment.filename.as_str())
            .filter(|filename| tail.starts_with(filename))
            .max_by_key(|filename| filename.len());
        if matched.is_some() {
            continue;
        }
        let candidate = attachment_reference_candidate(tail, code_delimiter_len);
        if candidate.is_empty() {
            continue;
        }
        let warning = format!(
            "attachment reference 'attachment:{}{}' does not match an attachment on {}; add the attachment or correct the filename",
            if ticket_label == owner.slug {
                String::new()
            } else {
                format!("[{ticket_label}]")
            },
            candidate,
            ticket_label,
        );
        if seen.insert(warning.clone()) {
            warnings.push(warning);
        }
    }
    warnings
}

fn attachment_reference_candidate(tail: &str, code_delimiter_len: usize) -> &str {
    let code_end = (code_delimiter_len > 0)
        .then(|| tail.find(&"`".repeat(code_delimiter_len)))
        .flatten();
    let end = code_end.unwrap_or_else(|| {
        tail.char_indices()
            .find_map(|(index, character)| character.is_whitespace().then_some(index))
            .unwrap_or(tail.len())
    });
    tail[..end].trim().trim_end_matches(|character: char| {
        matches!(character, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']')
    })
}

/// Delete one note while preserving the ticket and remaining note order.
pub fn delete_note(
    store: &FsStore,
    ticket_id: &Ulid,
    note_id: &Ulid,
    now: Timestamp,
) -> Result<Ticket, StoreError> {
    store.with_ticket_transaction(|| {
        let mut ticket = store.read_ticket(ticket_id)?;
        if !ticket.notes.iter().any(|note| &note.id == note_id) {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("note {note_id}"),
            )));
        }
        ticket.notes.retain(|note| {
            &note.id != note_id && note.ai_feedback_for_note().as_ref() != Some(note_id)
        });
        ticket.updated_at = now;
        store.write_ticket_committing(&ticket)?;
        Ok(ticket)
    })
}

/// Record a close outcome (`docs/02` §2.6a). Closing **settles the status**: a
/// close_reason may never coexist with an active status (not_started/started), so an
/// active ticket is moved to `completed` (stamping `completed_at`). A ticket already
/// in another terminal status (verified/deleted/archive/moved) keeps that status —
/// closing a verified ticket doesn't downgrade it. The inverse (moving back to an
/// active status clears the close annotation) lives in [`update`] (HS2-3XHT9P).
pub fn close(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    reason: CloseReason,
    duplicate_of: Option<String>,
) -> Result<Ticket, OpError> {
    close_as(store, id, now, reason, duplicate_of, None)
}

/// [`close`], attributing the completion transition it may append to `actor`
/// (HS2-32QDZ3).
pub fn close_as(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    reason: CloseReason,
    duplicate_of: Option<String>,
    actor: Option<&hotsheet_model::NoteActor>,
) -> Result<Ticket, OpError> {
    store.with_ticket_transaction(|| {
        if reason == CloseReason::Duplicate && duplicate_of.is_none() {
            return Err(OpError::DuplicateNeedsTarget);
        }
        let mut t = store.read_ticket(id)?;
        guard_ordinary_completion(store, &t)?;
        t.close_reason = Some(reason);
        t.closed_at = Some(now.clone());
        t.duplicate_of = duplicate_of;
        // A close_reason can't sit on an active status — settle it to `completed` (a ticket
        // already in another terminal status keeps it). This is the write-side half of the
        // invariant `update` enforces from the other direction (HS2-3XHT9P).
        if t.status.is_active() {
            let previous_status = t.status;
            t.status = Status::Completed;
            t.started_phase = None;
            if t.completed_at.is_none() {
                t.completed_at = Some(now.clone());
            }
            append_status_transition(&mut t, previous_status, Status::Completed, &now);
            stamp_last_note_actor(&mut t, actor);
        }
        // A closed ticket is no longer Up Next, whatever its status field (HS2-55610S).
        t.up_next = false;
        end_claim(&mut t, &now);
        t.updated_at = now;
        store.write_ticket_committing(&t)?;
        Ok(t)
    })
}

// ---- cross-store copy / move (docs/02 §2.13, HS2-60) -----------------------------

/// Copy a ticket into another store as a **new** ticket (new ULID, destination prefix),
/// carrying the same content + attachments and recording `copied_from` provenance. The
/// source is untouched. Workflow/coordination/close/move state is reset — a copy is a fresh
/// idea (HS1's copy = a new ticket number). `new_id` is caller-minted; `now` stamps it.
pub fn copy_ticket(
    src: &FsStore,
    dest: &FsStore,
    id: &Ulid,
    new_id: Ulid,
    now: Timestamp,
) -> Result<Ticket, OpError> {
    src.with_store_pair_transaction(dest, || {
        let orig = src.read_ticket(id)?;
        let dest_prefix = dest.metadata()?.ticket_prefix;

        let mut t = orig.clone();
        t.id = new_id;
        t.slug = derive_slug(&new_id, &dest_prefix);
        t.copied_from = Some(*id);
        t.created_at = now.clone();
        t.updated_at = now;
        // A fresh copy starts clean: no claim, no close/move annotation, off Up Next.
        t.status = Status::NotStarted;
        t.started_phase = None;
        t.up_next = false;
        // HS2-BY7MKY: every live-claim field, the ETA included, through the one helper.
        clear_claim_fields(&mut t);
        t.claim_count = 0;
        t.claim_history.clear();
        t.completed_at = None;
        t.verified_at = None;
        t.closed_at = None;
        t.close_reason = None;
        t.duplicate_of = None;
        t.moved_to_store = None;
        t.moved_at = None;

        // HS2-52EM6V: the attachments land first and are committed with the ticket, so a
        // failed copy leaves no ticket behind and a finished one leaves the store clean.
        let attachments = TransferredAttachments::copy(src, dest, id, &new_id)?;
        if let Err(error) = dest.write_ticket_with_paths_committing(&t, &[attachments.dir()]) {
            attachments.roll_back();
            return Err(error.into());
        }
        Ok(t)
    })
}

/// The result of a [`move_ticket`]: the live ticket now in the destination, and the
/// tombstone/redirect left in the source.
#[derive(Debug, Clone)]
pub struct MoveOutcome {
    pub moved: Ticket,
    pub tombstone: Ticket,
}

/// Move a ticket to another store, **keeping the same ULID** so references survive
/// (`docs/02` §2.13). The destination gets the ticket (destination prefix → new slug) +
/// attachments; the source keeps a `status: moved` tombstone whose `moved_to_store` is the
/// destination's `instanceId` (assigned when missing), never a filesystem path, so it is
/// the same on every clone and survives a directory move (HS2-TM3JDS). Note:
/// git never forgets — this does **not** purge the ticket from the source's history/remote
/// (see the retention caveat); callers surface that warning.
pub fn move_ticket(
    src: &FsStore,
    dest: &FsStore,
    id: &Ulid,
    now: Timestamp,
) -> Result<MoveOutcome, OpError> {
    src.with_store_pair_transaction(dest, || {
        let orig = src.read_ticket(id)?;
        guard_ordinary_retirement(src, &orig)?;
        guard_ordinary_retirement(dest, &orig)?;
        let dest_metadata = dest.metadata()?;
        let dest_prefix = dest_metadata.ticket_prefix;
        // HS2-TM3JDS: a legacy destination gains its identity here, under the store lock,
        // committed with the store as `ensure_instance_id` always does.
        let dest_id = match dest_metadata.instance_id {
            Some(id) => id,
            None => dest.ensure_instance_id()?,
        };

        // Destination: same ULID, destination slug; it's the live instance.
        let mut moved = orig.clone();
        moved.slug = derive_slug(id, &dest_prefix);
        // HS2-0JG1S0 (docs/02 §2.13, docs/36 §36.14): a move ends a live claim. The claim
        // was granted by the source store's backend; the destination never granted it, so
        // carrying it would leave a frontmatter claim no destination marker backs. The
        // holder claims again in the destination if it keeps working.
        end_claim(&mut moved, &now);
        moved.updated_at = now.clone();
        moved.moved_to_store = None;
        moved.moved_at = None;
        // HS2-52EM6V: attachments first, then the destination ticket committed with them;
        // a failure before the tombstone takes the destination copy back out, so the ULID
        // is never live in both stores.
        let attachments = TransferredAttachments::copy(src, dest, id, id)?;
        let dest_ticket = dest.ticket_path(id);
        let dest_had_ticket = dest_ticket.exists();
        let roll_back_destination = || {
            if !dest_had_ticket {
                let _ = std::fs::remove_file(&dest_ticket); // best-effort rollback
            }
            attachments.roll_back();
        };
        if let Err(error) = dest.write_ticket_with_paths_committing(&moved, &[attachments.dir()]) {
            roll_back_destination();
            return Err(error.into());
        }

        // Source: a tombstone/redirect the UI hides (status = moved).
        let mut tombstone = orig;
        let previous_status = tombstone.status;
        tombstone.status = Status::Moved;
        tombstone.started_phase = None;
        if previous_status != Status::Moved {
            append_status_transition(&mut tombstone, previous_status, Status::Moved, &now);
        }
        tombstone.moved_to_store = Some(dest_id);
        tombstone.moved_at = Some(now.clone());
        tombstone.up_next = false;
        // HS2-BY7MKY: a tombstone holds no live claim, its ETA and worker label included.
        // HS2-0JG1S0: the Release event dated with this write lets `claim_gate::after_write`
        // delete the source store's marker, as every other claim-ending write does.
        end_claim(&mut tombstone, &now);
        tombstone.updated_at = now;
        let source_attachments = src.attachment_dir(id);
        if let Err(error) = src.write_ticket_with_paths_committing(
            &tombstone,
            std::slice::from_ref(&source_attachments),
        ) {
            roll_back_destination();
            return Err(error.into());
        }
        // The attachments now live in the destination; drop the source working-tree copy
        // (git history still retains them — that's the retention caveat). The tombstone's
        // commit runs when the store pair's lock is released, so it records the removal
        // too (HS2-52EM6V).
        let _ = std::fs::remove_dir_all(&source_attachments);

        Ok(MoveOutcome { moved, tombstone })
    })
}

/// HS2-52EM6V: a ticket's attachments copied into another store for a copy or move,
/// which a failed transfer takes back out. A directory that was already there is never
/// removed.
struct TransferredAttachments {
    dir: std::path::PathBuf,
    created: bool,
}

impl TransferredAttachments {
    fn copy(src: &FsStore, dest: &FsStore, src_id: &Ulid, dest_id: &Ulid) -> Result<Self, OpError> {
        let dir = dest.attachment_dir(dest_id);
        let created = std::fs::symlink_metadata(&dir).is_err();
        let copied = Self { dir, created };
        if let Err(error) = copy_attachments(src, dest, src_id, dest_id) {
            copied.roll_back();
            return Err(error);
        }
        Ok(copied)
    }

    /// The directory the destination's commit names (absent when nothing was copied).
    fn dir(&self) -> std::path::PathBuf {
        self.dir.clone()
    }

    fn roll_back(&self) {
        if self.created {
            let _ = std::fs::remove_dir_all(&self.dir); // best-effort rollback
        }
    }
}

/// Copy a ticket's attachment files from one store to another (best-effort: no attachments
/// dir → nothing to do).
fn copy_attachments(
    src: &FsStore,
    dest: &FsStore,
    src_id: &Ulid,
    dest_id: &Ulid,
) -> Result<(), OpError> {
    let from = src.attachment_dir(src_id);
    let to = dest.attachment_dir(dest_id);
    let entries = match std::fs::read_dir(&from) {
        Ok(entries) => entries,
        Err(ref e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(StoreError::Io(e).into()),
    };
    std::fs::create_dir_all(&to).map_err(StoreError::Io)?;
    for entry in entries {
        let entry = entry.map_err(StoreError::Io)?;
        copy_attachment_entry(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

fn copy_attachment_entry(from: &std::path::Path, to: &std::path::Path) -> Result<(), OpError> {
    if from.is_dir() {
        std::fs::create_dir_all(to).map_err(StoreError::Io)?;
        for entry in std::fs::read_dir(from).map_err(StoreError::Io)? {
            let entry = entry.map_err(StoreError::Io)?;
            copy_attachment_entry(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(from, to).map_err(StoreError::Io)?;
    }
    Ok(())
}

// ---- human assignment (docs/10 §10.2, HS2-20) ------------------------------------

/// Set a ticket's `assignees` (people expected to *do* it) and/or **add** review requests
/// (people wanted in the loop). Assignees are **replaced** (`None` = leave unchanged); review
/// requests are **appended**, deduped by their own ULID `by`, so they set-union across
/// workers exactly like notes — two people adding a reviewer never conflict. Person identity
/// is the git email; the `people.json` roster (see [`crate::roster`]) maps it to a name.
pub fn assign(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    set_assignees: Option<Vec<String>>,
    add_reviews: Vec<ReviewRequest>,
) -> Result<Ticket, StoreError> {
    assign_changes(store, id, now, set_assignees, add_reviews, &[])
}

/// Whether `selector` names `request`: its own ULID `by`, or the requested person's git
/// email (case-insensitive), which matches every request for that person (HS2-GWT24J).
pub fn review_request_matches(request: &ReviewRequest, selector: &str) -> bool {
    let selector = selector.trim();
    request.by.to_string().eq_ignore_ascii_case(selector)
        || request.who.eq_ignore_ascii_case(selector)
}

/// [`assign`] that also **removes** review requests (HS2-GWT24J, docs/10 §10.2). Each
/// entry of `remove_reviews` is a request's ULID `by` or a person's git email, which
/// removes every request for that person. Removals apply before `add_reviews`, so one call
/// can replace a person's request. A selector that matches nothing is a no-op, so a
/// repeated clear is idempotent. A removal syncs through the merge's base-relative delete
/// (docs/17 `review_requests`, HS2-3154K8): it stays removed when another clone kept the
/// request unchanged, and a request another clone added concurrently survives.
pub fn assign_changes(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    set_assignees: Option<Vec<String>>,
    add_reviews: Vec<ReviewRequest>,
    remove_reviews: &[String],
) -> Result<Ticket, StoreError> {
    assign_if(
        store,
        id,
        now,
        set_assignees,
        add_reviews,
        remove_reviews,
        |_| Ok::<(), StoreError>(()),
    )
}

/// [`assign_changes`] that first checks `precondition` on the ticket read under the ticket
/// transaction, writing nothing when it refuses (HS2-6PDA6C). Routes pass the caller's
/// `expected_token` this way, so a stale assignment cannot replace an assignee set or remove
/// a review request that changed since it was read.
pub fn assign_if<E: From<StoreError>>(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    set_assignees: Option<Vec<String>>,
    mut add_reviews: Vec<ReviewRequest>,
    remove_reviews: &[String],
    precondition: impl FnOnce(&Ticket) -> Result<(), E>,
) -> Result<Ticket, E> {
    store.with_ticket_transaction(|| {
        let mut t = store.read_ticket(id)?;
        precondition(&t)?;
        if !remove_reviews.is_empty() {
            t.review_requests.retain(|request| {
                !remove_reviews
                    .iter()
                    .any(|selector| review_request_matches(request, selector))
            });
        }
        if let Some(assignees) = set_assignees {
            let mut seen = HashSet::new();
            t.assignees = assignees
                .into_iter()
                .filter(|e| seen.insert(e.clone()))
                .collect();
        }
        let requester = crate::current_user_email(store.root());
        for r in &mut add_reviews {
            if r.requested_by.is_none() {
                r.requested_by.clone_from(&requester);
            }
        }
        for r in add_reviews {
            if !t.review_requests.iter().any(|x| x.by == r.by) {
                t.review_requests.push(r);
            }
        }
        t.updated_at = now;
        store.write_ticket_committing(&t)?;
        Ok(t)
    })
}

// ---- claim / lease ---------------------------------------------------------------

/// A non-empty user-facing reason is the single source of truth for blocked state.
/// Dependency edges remain structured context, but cannot create an invisible block.
pub fn is_blocked(t: &Ticket, _done: &HashSet<Ulid>) -> bool {
    t.blocked_reason
        .as_deref()
        .is_some_and(|reason| !reason.trim().is_empty())
}

/// The re-evaluation prompt shown when an explicit claim or renewal holds a blocked ticket
/// (HS2-BAK4BC). Claims never refuse a blocked ticket: its reason is a note about known
/// state that the holder may need to update, re-evaluate, or clear. `None` when unblocked.
pub fn blocked_claim_notice(t: &Ticket) -> Option<String> {
    let reason = t.blocked_reason.as_deref()?.trim();
    if reason.is_empty() {
        return None;
    }
    Some(format!(
        "Blocked: {reason}. Re-evaluate it: update it with `edit {slug} --blocked-reason <text>` \
         or clear it with `edit {slug} --clear-blocked-reason` when it no longer applies.",
        slug = t.slug
    ))
}

/// A claim is available if unclaimed, lease-less (stale), or the lease is at/before `now`.
pub fn claim_available(t: &Ticket, now: &Timestamp) -> bool {
    match (&t.claimed_by, &t.claim_lease_expires_at) {
        (None, _) | (Some(_), None) => true,
        (Some(_), Some(exp)) => exp.chronological_cmp(now) != Some(Ordering::Greater),
    }
}

/// Verify the current exact attempt without substituting a worker's older history record.
/// An unbound store cannot establish cross-host authority from a divergent projection.
pub fn exact_live_claim_attempt(
    store: &FsStore,
    ticket: &Ticket,
    worker: &str,
    now: &Timestamp,
) -> Result<Option<Ulid>, OpError> {
    if ticket.claimed_by.as_deref() != Some(worker) || claim_available(ticket, now) {
        return Ok(None);
    }
    validate_unbound_claim(store, ticket, now)?;
    Ok(claim_provenance::latest_claim(ticket)
        .filter(|event| event.worker == worker)
        .map(|event| event.id))
}

fn validate_unbound_claim(
    store: &FsStore,
    ticket: &Ticket,
    now: &Timestamp,
) -> Result<(), OpError> {
    if let Err(error) = claim_provenance::validate_local(ticket, now)
        && claim_gate::ticket_gate(store)?.is_none()
    {
        return Err(error);
    }
    Ok(())
}

/// Claim the next available ticket for `worker` (open, unblocked, unclaimed/expired),
/// preferring Up Next, then priority, then creation order. `None` if nothing is free.
/// This is the LOCAL primitive; distributed CAS layers on top (HS2-84).
pub fn claim_next(
    store: &FsStore,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
) -> Result<Option<Ticket>, StoreError> {
    claim_next_with_eta(store, now, lease_expires, worker, label, None)
}

/// The longest estimate a worker may give: anything further out is not a working estimate.
pub const MAX_CLAIM_ETA_DAYS: i64 = 14;

/// Check a worker's estimated completion time (HS2-DQQ0AX): a valid timestamp after `now` and
/// at most [`MAX_CLAIM_ETA_DAYS`] ahead.
pub fn validate_claim_eta(now: &Timestamp, eta: &Timestamp) -> Result<(), OpError> {
    let (Some(now_at), Some(eta_at)) = (now.instant(), eta.instant()) else {
        return Err(OpError::InvalidEta(format!(
            "'{}' is not an RFC 3339 timestamp",
            eta.as_str()
        )));
    };
    if eta_at <= now_at {
        return Err(OpError::InvalidEta(format!(
            "'{}' is not in the future",
            eta.as_str()
        )));
    }
    if eta_at - now_at > time::Duration::days(MAX_CLAIM_ETA_DAYS) {
        return Err(OpError::InvalidEta(format!(
            "'{}' is more than {MAX_CLAIM_ETA_DAYS} days away",
            eta.as_str()
        )));
    }
    Ok(())
}

/// HS2-1D5NM4: the one default lease length for ticket claims on every surface.
pub const DEFAULT_LEASE_MINUTES: i64 = 30;
/// HS2-1D5NM4: the longest lease a claim may take at once; long work renews.
pub const MAX_LEASE_MINUTES: i64 = 24 * 60;

/// HS2-1D5NM4: the lease length for a claim or renewal, `DEFAULT_LEASE_MINUTES` when the
/// caller gives none. Zero, negative and oversized values are refused instead of creating an
/// already-expired lease or overflowing the timestamp arithmetic.
pub fn claim_lease_minutes(requested: Option<i64>) -> Result<i64, OpError> {
    let minutes = requested.unwrap_or(DEFAULT_LEASE_MINUTES);
    if (1..=MAX_LEASE_MINUTES).contains(&minutes) {
        Ok(minutes)
    } else {
        Err(OpError::InvalidLease(minutes))
    }
}

/// HS2-1D5NM4: the worker identity for claim, claim-next, renew and release. There is no
/// shared default: a caller names itself, so two unconfigured agents cannot renew or release
/// each other's claims. Surrounding whitespace is ignored and an empty id is missing.
pub fn claim_worker(requested: Option<&str>) -> Result<String, OpError> {
    requested
        .map(str::trim)
        .filter(|worker| !worker.is_empty())
        .map(str::to_owned)
        .ok_or(OpError::WorkerRequired)
}

/// Parse a worker's ETA (HS2-DQQ0AX) given as an RFC 3339 timestamp or as a duration from
/// `now` such as `45m`, `2h`, `1h30m`, or `1d` (units `d`, `h`, `m`, `s`), then validate it
/// with [`validate_claim_eta`].
pub fn parse_claim_eta(now: &Timestamp, raw: &str) -> Result<Timestamp, OpError> {
    let raw = raw.trim();
    let eta = if raw.contains('T') {
        Timestamp::new(raw)
    } else {
        let invalid = || {
            OpError::InvalidEta(format!(
                "'{raw}' is neither an RFC 3339 timestamp nor a duration such as 45m, 2h, or 1h30m"
            ))
        };
        let now_at = now.instant().ok_or_else(invalid)?;
        let (mut total, mut digits) = (time::Duration::ZERO, String::new());
        for character in raw.chars() {
            if character.is_ascii_digit() {
                digits.push(character);
                continue;
            }
            let amount: i64 = digits.parse().map_err(|_| invalid())?;
            digits.clear();
            total += match character.to_ascii_lowercase() {
                'd' => time::Duration::days(amount),
                'h' => time::Duration::hours(amount),
                'm' => time::Duration::minutes(amount),
                's' => time::Duration::seconds(amount),
                _ => return Err(invalid()),
            };
        }
        if !digits.is_empty() || total == time::Duration::ZERO {
            return Err(invalid());
        }
        Timestamp::from_datetime(now_at + total)
    };
    validate_claim_eta(now, &eta)?;
    Ok(eta)
}

/// When the live claim began: the holder's most recent `claim` event (HS2-XQMDQB). Renewals
/// and holder retries keep the start; a release, takeover, or new acquisition starts anew.
pub fn claim_started_at(t: &Ticket) -> Option<&Timestamp> {
    let holder = t.claimed_by.as_deref()?;
    t.claim_history
        .iter()
        .rev()
        .take_while(|event| event.kind != ClaimEventKind::Release)
        .filter(|event| event.kind == ClaimEventKind::Claim && event.worker == holder)
        .map(|event| &event.at)
        .next()
}

/// Whether the live claim's ETA has passed at `now`, so the holder should re-estimate.
pub fn claim_eta_expired(t: &Ticket, now: &Timestamp) -> bool {
    t.claimed_by.is_some()
        && t.claim_eta_at
            .as_ref()
            .and_then(|eta| eta.chronological_cmp(now))
            .is_some_and(|order| order != Ordering::Greater)
}

/// Whether automatic claim-next may select `t` at `now`: open, unblocked, without a live
/// lease, and not waiting on remote CI in `final_testing`. Only automatic selection skips
/// a blocked ticket; an exact claim may still take it (HS2-BAK4BC).
fn claim_next_eligible(t: &Ticket, done: &HashSet<Ulid>, now: &Timestamp) -> bool {
    auto_selectable(t)
        && !is_blocked(t, done)
        && claim_available(t, now)
        && t.started_phase != Some(StartedPhase::FinalTesting)
}

/// HS2-NHEJ10 (docs/10 §10.4): which human assignment claim-next may select from, so a
/// person's agents drain that person's queue. Matching is exact, like the `ls --assignee`
/// facet. A human assignment never blocks a worker; it only scopes automatic selection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ClaimNextAssignee {
    /// Every eligible ticket, assigned or not (the unfiltered queue).
    #[default]
    Any,
    /// Only tickets whose assignees include this person.
    Person(String),
    /// Only tickets with no assignee.
    Unassigned,
    /// The assignment selection also respects the project's milestone focus.
    Focused {
        assignee: Box<Self>,
        focus: crate::settings::MilestoneFocus,
    },
}

impl ClaimNextAssignee {
    pub fn with_focus(self, focus: crate::settings::MilestoneFocus) -> Self {
        if focus.restricted() {
            Self::Focused {
                assignee: Box::new(self),
                focus,
            }
        } else {
            self
        }
    }

    /// Build the filter from a surface's `assignee` / `unassigned` inputs. `me` (any case)
    /// is the `user.email` configured for `identity_root`, as for `ls --assignee me`; an
    /// unresolvable `me`, an empty assignee, or both inputs at once is refused rather than
    /// silently widening the queue.
    pub fn from_request(
        assignee: Option<&str>,
        unassigned: bool,
        identity_root: &std::path::Path,
    ) -> Result<Self, OpError> {
        match (assignee.map(str::trim), unassigned) {
            (Some(_), true) => Err(OpError::InvalidAssigneeFilter(
                "pass either an assignee or unassigned, not both".into(),
            )),
            (None, true) => Ok(Self::Unassigned),
            (None, false) => Ok(Self::Any),
            (Some(""), false) => Err(OpError::InvalidAssigneeFilter(
                "the assignee is empty".into(),
            )),
            (Some(raw), false) => crate::resolve_me(raw, identity_root)
                .map(Self::Person)
                .ok_or_else(|| {
                    OpError::InvalidAssigneeFilter(
                        "cannot resolve 'me': no git user.email configured".into(),
                    )
                }),
        }
    }

    /// Whether automatic selection may take `t` under this filter.
    pub fn admits(&self, t: &Ticket) -> bool {
        match self {
            Self::Any => true,
            Self::Person(person) => t.assignees.iter().any(|assignee| assignee == person),
            Self::Unassigned => t.assignees.is_empty(),
            Self::Focused { assignee, focus } => {
                assignee.admits(t) && focus.admits(t.milestone.as_deref())
            }
        }
    }
}

/// The claim-next queue order: Up Next first, then priority, then creation order (ULID).
fn claim_next_order(a: &Ticket, b: &Ticket) -> Ordering {
    b.up_next
        .cmp(&a.up_next)
        .then(priority_rank(a.priority).cmp(&priority_rank(b.priority)))
        .then(a.id.cmp(&b.id))
}

fn apply_next_claim(
    t: &mut Ticket,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
    actor: Option<&hotsheet_model::NoteActor>,
) {
    t.claimed_by = Some(worker.to_string());
    t.claim_lease_expires_at = Some(lease_expires);
    t.claim_eta_at = eta;
    t.worker_label = label;
    t.claim_count += 1;
    let lease_expires_at = t.claim_lease_expires_at.clone();
    let worker_label = t.worker_label.clone();
    append_claim_event(
        t,
        ClaimEventKind::Claim,
        worker,
        now,
        lease_expires_at,
        worker_label,
    );
    t.updated_at = now.clone();
    start_claimed_ticket(t, now, actor);
}

fn claim_next_queue<'a>(
    tickets: Vec<Ticket>,
    now: &'a Timestamp,
    local: bool,
    assignee: &'a ClaimNextAssignee,
) -> impl Iterator<Item = Ticket> + use<'a> {
    let done: HashSet<Ulid> = tickets
        .iter()
        .filter(|t| is_done(t))
        .map(|t| t.id)
        .collect();
    tickets
        .into_iter()
        .filter(move |t| claim_next_eligible(t, &done, now))
        .filter(move |t| assignee.admits(t))
        .filter(move |t| !local || !claim_provenance::conflicted(t, now))
}

/// The ticket [`claim_next_with_eta`] would select at `now`, without claiming it.
pub fn peek_claim_next(store: &FsStore, now: &Timestamp) -> Result<Option<Ticket>, StoreError> {
    peek_claim_next_for(store, now, &ClaimNextAssignee::Any)
}

/// [`peek_claim_next`] scoped by human assignment (HS2-NHEJ10).
pub fn peek_claim_next_for(
    store: &FsStore,
    now: &Timestamp,
    assignee: &ClaimNextAssignee,
) -> Result<Option<Ticket>, StoreError> {
    let local = claim_gate::ticket_gate(store)?.is_none();
    Ok(claim_next_queue(store.list_tickets()?, now, local, assignee).min_by(claim_next_order))
}

/// [`claim_next`] that also records the worker's estimated completion time (HS2-DQQ0AX).
pub fn claim_next_with_eta(
    store: &FsStore,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
) -> Result<Option<Ticket>, StoreError> {
    claim_next_for(
        store,
        now,
        lease_expires,
        worker,
        label,
        eta,
        &ClaimNextAssignee::Any,
        None,
    )
}

/// [`claim_next_with_eta`] scoped by human assignment (HS2-NHEJ10, docs/10 §10.4). The
/// filter applies inside the store transaction, so a ticket reassigned away after an
/// earlier read is never claimed. `actor` attributes the activity notes the claim's start
/// writes (HS2-0YMSNB).
#[allow(clippy::too_many_arguments)] // reason: the claim's inputs plus the caller's actor for its activity notes (HS2-0YMSNB)
pub fn claim_next_for(
    store: &FsStore,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
    assignee: &ClaimNextAssignee,
    actor: Option<&hotsheet_model::NoteActor>,
) -> Result<Option<Ticket>, StoreError> {
    store.with_ticket_transaction(|| {
        let Some(gate) = claim_gate::ticket_gate(store)? else {
            // HS2-VPZGJK: a ticket another holder has in the bound backend is skipped.
            if let Some(port) = claim_port::port_gate(store)? {
                let mut queue: Vec<Ticket> =
                    claim_next_queue(store.list_tickets()?, now, true, assignee).collect();
                queue.sort_by(claim_next_order);
                for mut t in queue {
                    apply_next_claim(
                        &mut t,
                        now,
                        lease_expires.clone(),
                        worker,
                        label.clone(),
                        eta.clone(),
                        actor,
                    );
                    if port_next_claim(&port, &t, worker, now)? {
                        write_port_claim(store, &port, &t, worker, true)?;
                        return Ok(Some(t));
                    }
                }
                return Ok(None);
            }
            let Some(mut t) = claim_next_queue(store.list_tickets()?, now, true, assignee)
                .min_by(claim_next_order)
            else {
                return Ok(None);
            };
            apply_next_claim(&mut t, now, lease_expires, worker, label, eta, actor);
            store.write_ticket_committing(&t)?;
            return Ok(Some(t));
        };
        // HS2-WJF0D8: a ticket another machine holds through the backend is skipped.
        let mut queue: Vec<Ticket> =
            claim_next_queue(store.list_tickets()?, now, false, assignee).collect();
        queue.sort_by(claim_next_order);
        for mut t in queue {
            apply_next_claim(
                &mut t,
                now,
                lease_expires.clone(),
                worker,
                label.clone(),
                eta.clone(),
                actor,
            );
            if gated_next_claim(store, &gate, &t, worker, now)? {
                store.write_ticket_committing(&t)?;
                return Ok(Some(t));
            }
        }
        Ok(None)
    })
}

/// Take a claim-next candidate through the backend. `false` when another machine holds
/// it; the local ticket is then repaired to name that holder.
fn gated_next_claim(
    store: &FsStore,
    gate: &claim_gate::TicketGate,
    t: &Ticket,
    worker: &str,
    now: &Timestamp,
) -> Result<bool, StoreError> {
    match claim_gate::gate_claim(store, gate, t, worker, now)? {
        claim_gate::GateOutcome::HeldBy(holder) => {
            let mut current = store.read_ticket(&t.id)?;
            claim_gate::adopt_holder(gate, &mut current, &holder, now);
            store.write_ticket_committing(&current)?;
            Ok(false)
        }
        claim_gate::GateOutcome::Exclusive | claim_gate::GateOutcome::Provisional => Ok(true),
        claim_gate::GateOutcome::Retired(_) | claim_gate::GateOutcome::Missing => Ok(false),
    }
}

/// HS2-VPZGJK: take a claim-next candidate through the port. `false` when another holder
/// has it in the backend.
fn port_next_claim(
    port: &claim_port::PortGate,
    t: &Ticket,
    worker: &str,
    now: &Timestamp,
) -> Result<bool, StoreError> {
    Ok(
        port.acquire(t, worker, now, t.claim_lease_expires_at.as_ref())?
            == claim_port::Acquired::Granted,
    )
}

/// HS2-VPZGJK: write a ticket whose claim the port just granted. When the write fails, a
/// claim this write was taking is given back rather than left to lapse; a renewed one
/// keeps its earlier lease.
fn write_port_claim(
    store: &FsStore,
    port: &claim_port::PortGate,
    t: &Ticket,
    worker: &str,
    fresh: bool,
) -> Result<(), StoreError> {
    store
        .write_ticket_committing(t)
        .inspect_err(|_| {
            if fresh {
                let _ = port.release(t, worker); // reason: the write error is returned; a claim left behind lapses
            }
        })
        .map(|_| ())
}

/// HS2-VPZGJK: refuse a claim or renew the bound backend gave to another holder.
fn port_claim(
    port: &claim_port::PortGate,
    t: &Ticket,
    worker: &str,
    now: &Timestamp,
) -> Result<(), OpError> {
    match port.acquire(t, worker, now, t.claim_lease_expires_at.as_ref())? {
        claim_port::Acquired::Granted => Ok(()),
        claim_port::Acquired::HeldBy(holder) => Err(OpError::WrongWorker {
            detail: claim_gate::lost_detail(t, worker),
            slug: t.slug.clone(),
            holder,
            worker: worker.to_string(),
        }),
    }
}

/// The ticket claim-next selected and the assignment scope it was selected under; both are
/// re-checked inside the claim transaction (HS2-NHEJ10).
struct NextCandidate<'a> {
    id: &'a Ulid,
    assignee: &'a ClaimNextAssignee,
}

/// Claim the candidate for claim-next only while it is still eligible, and still in its
/// assignment scope, inside the store transaction. `None` means another worker took it,
/// or it otherwise left the queue, after it was selected; the caller selects again.
#[allow(clippy::too_many_arguments)] // reason: the claim's inputs plus the caller's actor for its activity notes (HS2-0YMSNB)
fn claim_next_candidate(
    store: &FsStore,
    candidate: NextCandidate<'_>,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
    actor: Option<&hotsheet_model::NoteActor>,
) -> Result<Option<Ticket>, StoreError> {
    let NextCandidate { id, assignee } = candidate;
    store.with_ticket_transaction(|| {
        let gate = claim_gate::ticket_gate(store)?;
        let Some(mut t) = claim_next_queue(store.list_tickets()?, now, gate.is_none(), assignee)
            .find(|t| t.id == *id)
        else {
            return Ok(None);
        };
        apply_next_claim(&mut t, now, lease_expires, worker, label, eta, actor);
        if let Some(gate) = gate {
            if !gated_next_claim(store, &gate, &t, worker, now)? {
                return Ok(None);
            }
        } else if let Some(port) = claim_port::port_gate(store)? {
            if !port_next_claim(&port, &t, worker, now)? {
                return Ok(None);
            }
            write_port_claim(store, &port, &t, worker, true)?;
            return Ok(Some(t));
        }
        store.write_ticket_committing(&t)?;
        Ok(Some(t))
    })
}

/// Re-selections after losing a cross-source race before claim-next falls back to each
/// source's own atomic claim-next in source precedence.
const CLAIM_NEXT_ACROSS_ATTEMPTS: usize = 16;

/// HS2-AV80C4: claim the next ticket across the local ticket stores of one project.
///
/// `stores` is in source precedence: the project's default source first, then the other
/// linked sources in registry order. The stores form one merged queue in the single-store
/// order (Up Next, then priority, then creation order); source precedence breaks a
/// remaining tie. Each claim is atomic within its store. When another worker takes the
/// selected ticket first, selection repeats against fresh state, so racing workers never
/// receive the same ticket and a lost race never reports an empty queue while work
/// remains. Returns the index of the claiming store with the claimed ticket.
pub fn claim_next_across_with_eta(
    stores: &[&FsStore],
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
) -> Result<Option<(usize, Ticket)>, StoreError> {
    claim_next_across_for(
        stores,
        now,
        lease_expires,
        worker,
        label,
        eta,
        &ClaimNextAssignee::Any,
        None,
    )
}

/// [`claim_next_across_with_eta`] scoped by human assignment (HS2-NHEJ10): every source,
/// every re-selection and the contention fallback apply the same filter. `actor`
/// attributes the claimed ticket's start activity (HS2-0YMSNB).
#[allow(clippy::too_many_arguments)] // reason: the claim's inputs plus the caller's actor for its activity notes (HS2-0YMSNB)
pub fn claim_next_across_for(
    stores: &[&FsStore],
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
    assignee: &ClaimNextAssignee,
    actor: Option<&hotsheet_model::NoteActor>,
) -> Result<Option<(usize, Ticket)>, StoreError> {
    if let [store] = stores {
        return Ok(claim_next_for(
            store,
            now,
            lease_expires,
            worker,
            label,
            eta,
            assignee,
            actor,
        )?
        .map(|ticket| (0, ticket)));
    }
    for _ in 0..CLAIM_NEXT_ACROSS_ATTEMPTS {
        let mut best: Option<(usize, Ticket)> = None;
        for (index, store) in stores.iter().enumerate() {
            let Some(candidate) = peek_claim_next_for(store, now, assignee)? else {
                continue;
            };
            // Strictly better only: an equal key keeps the earlier source.
            if best
                .as_ref()
                .is_none_or(|(_, current)| claim_next_order(&candidate, current).is_lt())
            {
                best = Some((index, candidate));
            }
        }
        let Some((index, candidate)) = best else {
            return Ok(None);
        };
        if let Some(claimed) = claim_next_candidate(
            stores[index],
            NextCandidate {
                id: &candidate.id,
                assignee,
            },
            now,
            lease_expires.clone(),
            worker,
            label.clone(),
            eta.clone(),
            actor,
        )? {
            return Ok(Some((index, claimed)));
        }
    }
    // Sustained contention: still never report an empty queue while a store has work.
    for (index, store) in stores.iter().enumerate() {
        if let Some(claimed) = claim_next_for(
            store,
            now,
            lease_expires.clone(),
            worker,
            label.clone(),
            eta.clone(),
            assignee,
            actor,
        )? {
            return Ok(Some((index, claimed)));
        }
    }
    Ok(None)
}

/// Claim one exact open ticket, blocked or not (HS2-BAK4BC). A retry by the live holder
/// is idempotent: it may extend the lease and update an explicit label, but does not
/// increment the historical claim count. Expired/stale claims are new acquisitions and do increment it.
pub fn claim(
    store: &FsStore,
    id: &Ulid,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
) -> Result<Ticket, OpError> {
    claim_with_eta(store, id, now, lease_expires, worker, label, None)
}

/// [`claim`] that also records the worker's estimated completion time (HS2-DQQ0AX). A new
/// acquisition replaces any estimate; a live holder's retry keeps it unless `eta` is given.
pub fn claim_with_eta(
    store: &FsStore,
    id: &Ulid,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
) -> Result<Ticket, OpError> {
    claim_with_options(
        store,
        id,
        now,
        lease_expires,
        worker,
        label,
        eta,
        ClaimStart::Start,
        None,
    )
}

/// Whether an exact claim starts the ticket it leases (HS2-QZVKDV).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClaimStart {
    /// A Not Started or Backlog ticket moves to Started at `analyzing` (the default).
    #[default]
    Start,
    /// Lease the ticket and leave its status, phase and activity notes as they are. A kept
    /// Backlog ticket stays Backlog, and its claim survives edits that keep it there
    /// (HS2-GC7T9C); automatic claim-next still never selects Backlog (HS2-K6Q8TW).
    Keep,
}

impl ClaimStart {
    /// The wire flag: `start: false` keeps the status; absent or `true` starts.
    #[must_use]
    pub fn from_flag(start: Option<bool>) -> Self {
        if start == Some(false) {
            Self::Keep
        } else {
            Self::Start
        }
    }

    /// Preparatory leases and explicit human work remain available during AI focus.
    pub fn requires_focus(self, actor: Option<&hotsheet_model::NoteActor>) -> bool {
        self == Self::Start
            && !actor.is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Human)
    }
}

/// [`claim_with_eta`] with an explicit [`ClaimStart`] (HS2-QZVKDV) and the caller's actor,
/// which attributes the activity notes a starting claim writes (HS2-0YMSNB).
#[allow(clippy::too_many_arguments)] // reason: claim_with_eta's arguments plus the start choice (HS2-QZVKDV) and actor (HS2-0YMSNB)
pub fn claim_with_options(
    store: &FsStore,
    id: &Ulid,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
    start: ClaimStart,
    actor: Option<&hotsheet_model::NoteActor>,
) -> Result<Ticket, OpError> {
    claim_with_options_in_focus(
        store,
        id,
        now,
        lease_expires,
        worker,
        label,
        eta,
        start,
        actor,
        &crate::settings::MilestoneFocus::default(),
    )
}

/// Check milestone membership within the same transaction that starts a new claim.
#[allow(clippy::too_many_arguments)] // reason: exact claim options and checkout focus (HS2-P3JFZW)
pub fn claim_with_options_in_focus(
    store: &FsStore,
    id: &Ulid,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
    start: ClaimStart,
    actor: Option<&hotsheet_model::NoteActor>,
    focus: &crate::settings::MilestoneFocus,
) -> Result<Ticket, OpError> {
    store.with_ticket_transaction(|| {
        let (mut t, fresh) = prepare_claim(store, id, now, lease_expires, worker, label, eta)?;
        if (fresh || t.status != Status::Started)
            && start.requires_focus(actor)
            && t.started_phase != Some(StartedPhase::FinalTesting)
            && !focus.admits(t.milestone.as_deref())
        {
            return Err(OpError::ClaimUnavailable {
                slug: t.slug.clone(),
                reason: "outside focused milestones",
            });
        }
        // HS2-WJF0D8: a store bound to a claim backend takes the claim there first.
        if let Some(gate) = claim_gate::ticket_gate(store)? {
            let outcome = if fresh {
                claim_gate::gate_claim(store, &gate, &t, worker, now)?
            } else {
                claim_gate::gate_reclaim(store, &gate, &t, worker, now)?
            };
            check_claim_outcome(store, &gate, &t, worker, now, outcome)?;
        } else if let Some(port) = claim_port::port_gate(store)? {
            // HS2-VPZGJK: a store bound through the port takes the claim there first.
            port_claim(&port, &t, worker, now)?;
            if start == ClaimStart::Start {
                start_claimed_ticket(&mut t, now, actor);
            }
            write_port_claim(store, &port, &t, worker, fresh)?;
            return Ok(t);
        }
        if start == ClaimStart::Start {
            start_claimed_ticket(&mut t, now, actor);
        }
        store.write_ticket_committing(&t)?;
        Ok(t)
    })
}

/// HS2-WJF0D8: the backend names another holder. Repair the local ticket to name it, so
/// every reader agrees with the backend, and refuse the claim naming that holder.
fn held_elsewhere(
    store: &FsStore,
    gate: &claim_gate::TicketGate,
    id: &Ulid,
    holder: &crate::gitref_cas::RefMarker,
    worker: &str,
    now: &Timestamp,
) -> Result<OpError, OpError> {
    let mut current = store.read_ticket(id)?;
    let before = current.clone();
    claim_gate::adopt_holder(gate, &mut current, holder, now);
    if current != before {
        store.write_ticket_committing(&current)?;
    }
    Ok(OpError::WrongWorker {
        detail: claim_gate::lost_detail(&current, worker),
        slug: current.slug,
        holder: gate.holder_name(holder),
        worker: worker.to_string(),
    })
}

/// Claim one exact ticket and transition a Not Started or Backlog ticket to Started in
/// the same durable write. This prevents callers from exposing a live worker claim
/// while the workflow status still says that nobody has begun the work.
pub fn claim_and_start(
    store: &FsStore,
    id: &Ulid,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
) -> Result<Ticket, OpError> {
    claim(store, id, now, lease_expires, worker, label)
}

/// A claim starts the work it leases: a Not Started or Backlog ticket moves to Started at
/// `analyzing` in the claim's own write (HS2-K6KG1T). Backlog was once left as it was,
/// which exposed a live claim on an inactive ticket that the next edit silently released.
///
/// HS2-0YMSNB: both activity notes carry the claiming caller's actor, like every other
/// activity a mutation writes; `None` (a caller that gave no actor) leaves them unattributed.
pub(crate) fn start_claimed_ticket(
    ticket: &mut Ticket,
    now: &Timestamp,
    actor: Option<&hotsheet_model::NoteActor>,
) {
    let previous = ticket.status;
    if !matches!(previous, Status::NotStarted | Status::Backlog) {
        return;
    }
    ticket.status = Status::Started;
    ticket.started_phase = Some(StartedPhase::Analyzing);
    append_status_transition(ticket, previous, Status::Started, now);
    stamp_last_note_actor(ticket, actor);
    append_started_phase_transition(ticket, None, now);
    stamp_last_note_actor(ticket, actor);
}

fn prepare_claim(
    store: &FsStore,
    id: &Ulid,
    now: &Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    label: Option<String>,
    eta: Option<Timestamp>,
) -> Result<(Ticket, bool), OpError> {
    let tickets = store.list_tickets()?;
    let mut t = tickets
        .iter()
        .find(|ticket| ticket.id == *id)
        .cloned()
        .ok_or_else(|| OpError::UnknownTicket(id.to_string()))?;
    if !is_unclosed_work(&t) {
        return Err(OpError::ClaimUnavailable {
            slug: t.slug,
            reason: "ticket is not open",
        });
    }
    // A blocked reason is a re-evaluable note about known state, not a claim fence
    // (HS2-BAK4BC): an explicit claim may take a blocked ticket so its holder can
    // update, re-evaluate, or clear the reason. Only automatic selection
    // (`claim_next_eligible`, distwork, the dispatcher) skips blocked tickets.

    let fresh = claim_available(&t, now);
    if fresh || t.claimed_by.as_deref() == Some(worker) {
        validate_unbound_claim(store, &t, now)?;
    }
    if !fresh {
        let holder = t
            .claimed_by
            .as_deref()
            .expect("an unavailable claim has a holder");
        if holder != worker {
            return Err(OpError::WrongWorker {
                detail: claim_gate::lost_detail(&t, worker),
                slug: t.slug,
                holder: holder.to_string(),
                worker: worker.to_string(),
            });
        }
        let extends = t
            .claim_lease_expires_at
            .as_ref()
            .and_then(|current| current.chronological_cmp(&lease_expires))
            == Some(Ordering::Less);
        let re_estimates = eta.is_some() && eta != t.claim_eta_at;
        if let Some(eta) = eta {
            t.claim_eta_at = Some(eta);
        }
        if extends || re_estimates {
            if extends {
                t.claim_lease_expires_at = Some(lease_expires.clone());
            }
            let lease_expires = t.claim_lease_expires_at.clone();
            let worker_label = label.clone().or_else(|| t.worker_label.clone());
            append_claim_event(
                &mut t,
                ClaimEventKind::Renew,
                worker,
                now,
                lease_expires,
                worker_label,
            );
        }
        if label.is_some() {
            t.worker_label = label;
        }
    } else {
        t.claimed_by = Some(worker.to_string());
        t.claim_lease_expires_at = Some(lease_expires);
        t.claim_eta_at = eta;
        t.worker_label = label;
        t.claim_count += 1;
        let lease_expires_at = t.claim_lease_expires_at.clone();
        let worker_label = t.worker_label.clone();
        append_claim_event(
            &mut t,
            ClaimEventKind::Claim,
            worker,
            now,
            lease_expires_at,
            worker_label,
        );
    }
    t.updated_at = now.clone();
    Ok((t, fresh))
}

/// Release a claim. Only the holding `worker` may release unless `force`.
pub fn release(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    worker: &str,
    force: bool,
) -> Result<Ticket, OpError> {
    store.with_ticket_transaction(|| {
        let mut t = store.read_ticket(id)?;
        if let Some(holder) = &t.claimed_by
            && holder != worker
            && !force
        {
            return Err(OpError::WrongWorker {
                detail: claim_gate::lost_detail(&t, worker),
                slug: t.slug.clone(),
                holder: holder.clone(),
                worker: worker.to_string(),
            });
        }
        if !force {
            validate_unbound_claim(store, &t, &now)?;
        }
        if t.claimed_by.is_none() {
            return Ok(t);
        }
        end_claim(&mut t, &now);
        t.updated_at = now;
        store.write_ticket_committing(&t)?;
        Ok(t)
    })
}

/// Outcomes of automatic exit cleanup. An unverified or preserved claim cannot
/// be treated as permission to take a replacement delivery route.
#[derive(Debug)]
pub enum AutomaticRelease {
    Released(Box<Ticket>),
    AlreadyClear,
    Reserved,
    Replaced,
    Unverified,
}

/// End only the exact attempt selected by a cleanup caller. Deliberate
/// cancellation continues to use [`release`].
pub fn release_automatic(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    worker: &str,
    attempt: Ulid,
) -> Result<AutomaticRelease, OpError> {
    release_automatic_timed(store, id, now, worker, attempt, None)
}

fn release_automatic_timed(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    worker: &str,
    attempt: Ulid,
    backend_time: Option<&mut Duration>,
) -> Result<AutomaticRelease, OpError> {
    use crate::claim_release::{self, ClaimAttempt, RemoteRelease};

    store.with_ticket_transaction(|| {
        let ticket = store.read_ticket(id)?;
        let local_clear = ticket.claimed_by.is_none();
        if !local_clear && !is_exact_claim(&ticket, worker, attempt) {
            return Ok(AutomaticRelease::Replaced);
        }
        let Some(gate) = claim_gate::ticket_gate(store)? else {
            return release_local_automatically(store, ticket, now);
        };
        let Some(identity) = ClaimAttempt::new(store, *id, attempt)? else {
            return Ok(AutomaticRelease::Unverified);
        };
        let owns = |holder: &str| gate.owns(holder, worker);
        let started = backend_time.is_some().then(Instant::now);
        let remote = if local_clear {
            claim_release::recover(&gate.cas, identity, owns)
        } else {
            claim_release::release(&gate.cas, identity, &now, owns)
        };
        if let (Some(elapsed), Some(started)) = (backend_time, started) {
            *elapsed += started.elapsed();
        }
        match remote {
            Ok(RemoteRelease::Confirmed(receipt)) => {
                match project_automatic_release(store, id, worker, attempt, &receipt)? {
                    Some(ticket) => Ok(AutomaticRelease::Released(Box::new(ticket))),
                    None => Ok(AutomaticRelease::AlreadyClear),
                }
            }
            Ok(RemoteRelease::Reserved) => Ok(AutomaticRelease::Reserved),
            Ok(RemoteRelease::Replaced) => Ok(AutomaticRelease::Replaced),
            Ok(RemoteRelease::Unverified) | Err(_) => Ok(AutomaticRelease::Unverified),
        }
    })
}

fn release_local_automatically(
    store: &FsStore,
    mut ticket: Ticket,
    now: Timestamp,
) -> Result<AutomaticRelease, OpError> {
    if store.metadata()?.managed_completion == Some(ManagedCompletionMode::CooperativeGit) {
        return Ok(AutomaticRelease::Unverified);
    }
    if claim_provenance::validate_local(&ticket, &now).is_err() {
        return Ok(AutomaticRelease::Unverified);
    }
    if ticket.claimed_by.is_none() {
        return Ok(AutomaticRelease::AlreadyClear);
    }
    let before = ticket.clone();
    end_claim(&mut ticket, &now);
    ticket.updated_at = now;
    let message = format!("{}: release automatic local claim", ticket.slug);
    store.write_ticket_changes_committing(&[(before, ticket.clone())], &message)?;
    Ok(AutomaticRelease::Released(Box::new(ticket)))
}

fn release_legacy_local_claim(
    store: &FsStore,
    observed: &Ticket,
    now: Timestamp,
) -> Result<AutomaticRelease, OpError> {
    store.with_ticket_transaction(|| {
        let ticket = store.read_ticket(&observed.id)?;
        if claim_gate::ticket_gate(store)?.is_some() {
            return Ok(AutomaticRelease::Unverified);
        }
        if ticket.claimed_by.is_none() {
            return release_local_automatically(store, ticket, now);
        }
        if ticket.claimed_by != observed.claimed_by
            || ticket.claim_lease_expires_at != observed.claim_lease_expires_at
            || ticket.claim_eta_at != observed.claim_eta_at
            || ticket.worker_label != observed.worker_label
            || ticket.claim_host != observed.claim_host
            || ticket.claim_count != observed.claim_count
            || ticket.claim_history != observed.claim_history
        {
            return Ok(AutomaticRelease::Replaced);
        }
        release_local_automatically(store, ticket, now)
    })
}

fn is_exact_claim(ticket: &Ticket, worker: &str, attempt: Ulid) -> bool {
    ticket.claimed_by.as_deref() == Some(worker)
        && claim_gate::attempt_id(ticket, worker) == Some(attempt)
}

pub(crate) fn project_automatic_release(
    store: &FsStore,
    id: &Ulid,
    worker: &str,
    attempt: Ulid,
    receipt: &crate::claim_release::ReleaseReceipt,
) -> Result<Option<Ticket>, StoreError> {
    let before = store.read_ticket(id)?;
    let already_projected = before.claim_history.iter().any(|event| {
        event.id == receipt.event && event.kind == ClaimEventKind::Release && event.worker == worker
    });
    if !is_exact_claim(&before, worker, attempt) {
        if already_projected {
            claim_gate::clear_provisional_attempt(store, *id, worker, attempt);
        }
        return Ok(None);
    }
    let mut ticket = before.clone();
    if !already_projected {
        ticket.claim_history.push(ClaimEvent {
            id: receipt.event,
            kind: ClaimEventKind::Release,
            worker: worker.to_owned(),
            at: receipt.released_at.clone(),
            lease_expires_at: None,
            eta_at: None,
            worker_label: None,
            host: None,
            reason: None,
            holder: None,
        });
    }
    clear_claim_fields(&mut ticket);
    if ticket.updated_at.chronological_cmp(&receipt.released_at) == Some(Ordering::Less) {
        ticket.updated_at = receipt.released_at.clone();
    }
    let message = format!("{}: recover automatic claim release", ticket.slug);
    store.write_ticket_changes_committing(&[(before, ticket.clone())], &message)?;
    claim_gate::clear_provisional_attempt(store, *id, worker, attempt);
    Ok(Some(ticket))
}

fn check_claim_outcome(
    store: &FsStore,
    gate: &claim_gate::TicketGate,
    ticket: &Ticket,
    worker: &str,
    now: &Timestamp,
    outcome: claim_gate::GateOutcome,
) -> Result<(), OpError> {
    match outcome {
        claim_gate::GateOutcome::Exclusive | claim_gate::GateOutcome::Provisional => Ok(()),
        claim_gate::GateOutcome::HeldBy(holder) => Err(held_elsewhere(
            store, gate, &ticket.id, &holder, worker, now,
        )?),
        claim_gate::GateOutcome::Retired(receipt) => {
            if let Some(attempt) = claim_gate::attempt_id(ticket, worker) {
                project_automatic_release(store, &ticket.id, worker, attempt, &receipt)?;
            }
            Err(OpError::NotClaimed(ticket.slug.clone()))
        }
        claim_gate::GateOutcome::Missing => Err(OpError::ClaimUnavailable {
            slug: ticket.slug.clone(),
            reason: "inspect the unverified shared claim before acquiring a new attempt",
        }),
    }
}

/// Release every claim `worker` holds in `store`, returning the released tickets. This is the
/// safety net for a session that ends without releasing its claims (HS2-1VAW1C): a launcher
/// gives the session a worker id and releases that id's claims when the session exits.
///
/// The scan is resilient (HS2-JRPA23): one unreadable ticket — corrupt on disk, or caught
/// mid-write by another process — must not abort the release of every other claim. Such a
/// ticket is skipped; its own claim, if any, still ends at lease expiry.
pub fn release_worker(
    store: &FsStore,
    now: Timestamp,
    worker: &str,
) -> Result<Vec<Ticket>, OpError> {
    let held: Vec<Ulid> = store
        .list_tickets_resilient()?
        .tickets
        .into_iter()
        .filter(|ticket| ticket.claimed_by.as_deref() == Some(worker))
        .map(|ticket| ticket.id)
        .collect();
    held.iter()
        .map(|id| release(store, id, now.clone(), worker, false))
        .collect()
}

/// Exit cleanup only releases the attempts it observed. Reserved and unverified
/// claims remain available to their current owner and are absent from the result.
pub fn release_worker_automatically(
    store: &FsStore,
    now: Timestamp,
    worker: &str,
) -> Result<Vec<Ticket>, OpError> {
    let mut released = Vec::new();
    for ticket in store
        .list_tickets_resilient()?
        .tickets
        .into_iter()
        .filter(|ticket| ticket.claimed_by.as_deref() == Some(worker))
    {
        let outcome = match claim_gate::attempt_id(&ticket, worker) {
            Some(attempt) => release_automatic(store, &ticket.id, now.clone(), worker, attempt)?,
            None => release_legacy_local_claim(store, &ticket, now.clone())?,
        };
        if let AutomaticRelease::Released(ticket) = outcome {
            released.push(*ticket);
        }
    }
    Ok(released)
}

/// One startup scan of a store for ended chat workers (HS2-P03SZJ). A worker
/// with an unverified or reserved release keeps its durable cleanup record.
#[derive(Debug)]
pub struct StartupClaimRecovery {
    pub released: Vec<Ticket>,
    pub pending_workers: HashSet<String>,
    pub first_error: Option<OpError>,
    pub scanned: usize,
    pub scan_time: Duration,
    pub release_time: Duration,
    pub backend_time: Duration,
}

pub fn release_startup_worker_claims(
    store: &FsStore,
    workers: &HashSet<String>,
    before: time::OffsetDateTime,
    stopping: impl Fn() -> bool,
) -> Result<StartupClaimRecovery, OpError> {
    let scan = Instant::now();
    let tickets = store.list_tickets_resilient()?.tickets;
    let mut result = StartupClaimRecovery {
        released: Vec::new(),
        pending_workers: HashSet::new(),
        first_error: None,
        scanned: tickets.len(),
        scan_time: scan.elapsed(),
        release_time: Duration::ZERO,
        backend_time: Duration::ZERO,
    };
    let release = Instant::now();
    for ticket in tickets {
        if stopping() {
            result.pending_workers.extend(workers.iter().cloned());
            break;
        }
        let Some(worker) = ticket
            .claimed_by
            .as_deref()
            .filter(|id| workers.contains(*id))
        else {
            continue;
        };
        let attempt = claim_gate::attempt_id(&ticket, worker);
        // The scan runs after serving begins. A worker name alone cannot identify
        // claims acquired on another process after this startup began.
        let observed_at = match attempt {
            Some(attempt) => ticket
                .claim_history
                .iter()
                .find(|event| event.id == attempt)
                .and_then(|event| event.at.instant()),
            // Legacy claims lack a claim event. A later edit makes them ambiguous.
            None => ticket.updated_at.instant(),
        };
        match observed_at {
            Some(at) if at >= before => continue,
            None => {
                result.pending_workers.insert(worker.to_owned());
                continue;
            }
            Some(_) => {}
        }
        let now = Timestamp::from_datetime(time::OffsetDateTime::now_utc());
        let outcome = match attempt {
            Some(attempt) => release_automatic_timed(
                store,
                &ticket.id,
                now,
                worker,
                attempt,
                Some(&mut result.backend_time),
            ),
            None => release_legacy_local_claim(store, &ticket, now),
        };
        match outcome {
            Ok(AutomaticRelease::Released(ticket)) => result.released.push(*ticket),
            Ok(AutomaticRelease::AlreadyClear | AutomaticRelease::Replaced) => {}
            Ok(AutomaticRelease::Reserved | AutomaticRelease::Unverified) => {
                result.pending_workers.insert(worker.to_owned());
            }
            Err(error) => {
                result.first_error.get_or_insert(error);
                result.pending_workers.insert(worker.to_owned());
            }
        }
    }
    result.release_time = release.elapsed();
    Ok(result)
}

/// Renew a claim's lease. Must be the holding `worker`.
pub fn renew(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    lease_expires: Timestamp,
    worker: &str,
) -> Result<Ticket, OpError> {
    renew_with_eta(store, id, now, lease_expires, worker, None)
}

/// [`renew`] that can also replace the worker's estimated completion time (HS2-DQQ0AX).
/// Without `eta` the current estimate is kept.
pub fn renew_with_eta(
    store: &FsStore,
    id: &Ulid,
    now: Timestamp,
    lease_expires: Timestamp,
    worker: &str,
    eta: Option<Timestamp>,
) -> Result<Ticket, OpError> {
    renew_with_eta_fenced(store, id, || (now, lease_expires), worker, eta, None)
}

/// Renew only the same live claim attempt. A guard must not extend a replacement
/// attempt, even when it uses the same worker id. The clock runs *inside* the
/// transaction after its lock is acquired, so contention cannot revive an expired
/// lease with a stale pre-lock timestamp (HS2-MFYYJ9).
pub fn renew_live_attempt_with_clock<F>(
    store: &FsStore,
    id: &Ulid,
    worker: &str,
    attempt: &Ulid,
    clock: F,
) -> Result<Ticket, OpError>
where
    F: FnOnce() -> (Timestamp, Timestamp),
{
    renew_with_eta_fenced(store, id, clock, worker, None, Some(attempt))
}

fn renew_with_eta_fenced<F>(
    store: &FsStore,
    id: &Ulid,
    clock: F,
    worker: &str,
    eta: Option<Timestamp>,
    attempt: Option<&Ulid>,
) -> Result<Ticket, OpError>
where
    F: FnOnce() -> (Timestamp, Timestamp),
{
    store.with_ticket_transaction(|| {
        let mut t = store.read_ticket(id)?;
        let gate = claim_gate::ticket_gate(store)?;
        // HS2-WJF0D8: a merge may have replaced this worker's claim in the frontmatter
        // while the backend still holds it for this worker; the backend wins.
        if let (Some(gate), Some(holder)) = (&gate, t.claimed_by.as_deref())
            && holder != worker
            && let Ok(Some((_, marker))) =
                gate.cas.read(&crate::gitref_cas::GitRefCas::ticket_ref(id))
            && gate.owns(&marker.worker, worker)
        {
            let at = t.updated_at.clone();
            claim_gate::adopt_holder(gate, &mut t, &marker, &at);
        }
        match &t.claimed_by {
            Some(holder) if holder == worker => {}
            Some(holder) => {
                return Err(OpError::WrongWorker {
                    detail: claim_gate::lost_detail(&t, worker),
                    slug: t.slug.clone(),
                    holder: holder.clone(),
                    worker: worker.to_string(),
                });
            }
            None => return Err(OpError::NotClaimed(t.slug.clone())),
        }
        let (now, lease_expires) = clock();
        if gate.is_none() {
            claim_provenance::validate_local(&t, &now)?;
        }
        if claim_available(&t, &now) {
            return Err(OpError::ClaimUnavailable {
                slug: t.slug,
                reason: "lease expired; inspect claim history and claim the exact ticket again",
            });
        }
        if lease_expires.chronological_cmp(&now) != Some(Ordering::Greater) {
            return Err(OpError::ClaimUnavailable {
                slug: t.slug,
                reason: "new lease must end after the renewal time",
            });
        }
        if attempt.is_some_and(|expected| {
            claim_provenance::latest_claim(&t)
                .is_none_or(|event| &event.id != expected || event.worker != worker)
        }) {
            return Err(OpError::ClaimUnavailable {
                slug: t.slug,
                reason: "claim attempt changed; inspect ownership before continuing",
            });
        }
        if let Some(gate) = &gate {
            let outcome = claim_gate::gate_renew(store, gate, &t, worker, &now, &lease_expires)?;
            check_claim_outcome(store, gate, &t, worker, &now, outcome)?;
        } else if let Some(port) = claim_port::port_gate(store)? {
            // HS2-VPZGJK: renew in the bound backend. A live local claim the backend has no
            // record of (taken before the binding) is acquired here; another holder wins.
            let mut renewed = t.clone();
            renewed.claim_lease_expires_at = Some(lease_expires.clone());
            port_claim(&port, &renewed, worker, &now)?;
        }
        t.claim_lease_expires_at = Some(lease_expires.clone());
        if let Some(eta) = eta {
            t.claim_eta_at = Some(eta);
        }
        let label = t.worker_label.clone();
        append_claim_event(
            &mut t,
            ClaimEventKind::Renew,
            worker,
            &now,
            Some(lease_expires),
            label,
        );
        t.updated_at = now;
        store.write_ticket_committing(&t)?;
        Ok(t)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::StoreMetadata;

    fn store() -> (tempfile::TempDir, FsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        (dir, store)
    }

    fn ts(s: &str) -> Timestamp {
        Timestamp::new(s)
    }

    fn titled(store: &FsStore, title: &str) -> Ticket {
        create(
            store,
            Ulid::new(),
            "HS",
            ts("2026-10-15T00:00:00Z"),
            NewTicket {
                title: title.into(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn hs2_p03szj_startup_recovery_keeps_new_and_unrelated_attempts() {
        let (_dir, store) = store();
        let old = "2026-10-15T00:01:00Z";
        let startup = ts("2026-10-15T00:02:00Z").instant().unwrap();
        let new = "2026-10-15T00:03:00Z";
        let claimed = |name, worker, acquired| {
            let ticket = titled(&store, name);
            claim(
                &store,
                &ticket.id,
                &ts(acquired),
                ts("2099-01-01T00:00:00Z"),
                worker,
                None,
            )
            .unwrap()
        };
        let ended = claimed("first ended drive", "fake-orphan-1", old);
        let also_ended = claimed("second ended drive", "fake-orphan-2", old);
        let live = claimed("new attempt", "fake-orphan-1", new);
        let replaced = claimed("replaced after the scan", "fake-orphan-1", old);
        let unrelated = claimed("unrelated claim", "terminal-live", old);
        let workers = HashSet::from(["fake-orphan-1".into(), "fake-orphan-2".into()]);

        let stopped = release_startup_worker_claims(&store, &workers, startup, || true).unwrap();
        assert!(stopped.released.is_empty());
        assert_eq!(stopped.pending_workers, workers);
        let replacement = std::cell::OnceCell::new();
        let recovery = release_startup_worker_claims(&store, &workers, startup, || {
            // This callback runs after the scan has already captured the old attempt.
            replacement.get_or_init(|| {
                let worker = "fake-orphan-1";
                release(&store, &replaced.id, ts(new), worker, false).unwrap();
                claim(
                    &store,
                    &replaced.id,
                    &ts(new),
                    ts("2099-01-01T00:00:00Z"),
                    worker,
                    None,
                )
                .unwrap()
            });
            false
        })
        .unwrap();
        assert_eq!(recovery.scanned, 5);
        assert_eq!(recovery.released.len(), 2);
        assert!(recovery.pending_workers.is_empty());
        assert!(recovery.first_error.is_none());
        for ticket in [ended, also_ended] {
            assert!(store.read_ticket(&ticket.id).unwrap().claimed_by.is_none());
        }
        for ticket in [live, unrelated, replacement.into_inner().unwrap()] {
            let preserved = store.read_ticket(&ticket.id).unwrap();
            assert_eq!(preserved.claimed_by, ticket.claimed_by);
            assert_eq!(preserved.claim_history, ticket.claim_history);
        }
    }

    /// HS2-DQJPW0: the claim lifecycle records this host, a ticket synced from another host
    /// reads as remote, a legacy claim's origin stays unknown, and release clears it.
    #[test]
    fn hs2_dqjpw0_claims_record_their_host_through_the_lifecycle() {
        use crate::claim_host::{ClaimOrigin, claim_origin, local_host_id};
        let (_dir, store) = store();
        let local = local_host_id().expect("the isolated test home holds a host id");
        let t = titled(&store, "synthetic host");
        assert_eq!(t.claim_host, None);
        let now = ts("2026-10-15T00:01:00Z");
        let claimed = claim(&store, &t.id, &now, ts("2026-10-15T00:31:00Z"), "w1", None).unwrap();
        assert_eq!(claimed.claim_host.as_deref(), Some(local.as_str()));
        assert_eq!(
            claimed.claim_history[0].host.as_deref(),
            Some(local.as_str())
        );
        assert_eq!(
            claim_origin(&claimed, Some(&local)),
            Some(ClaimOrigin::Local)
        );
        assert_eq!(
            crate::ApiTicket::from(&claimed).claim_origin,
            Some(ClaimOrigin::Local)
        );
        let renewed = renew(
            &store,
            &t.id,
            ts("2026-10-15T00:02:00Z"),
            ts("2026-10-15T00:40:00Z"),
            "w1",
        )
        .unwrap();
        assert_eq!(renewed.claim_host.as_deref(), Some(local.as_str()));
        assert_eq!(
            renewed.claim_history.last().unwrap().host.as_deref(),
            Some(local.as_str())
        );

        // The same claim as another host wrote it, seen through the synced store.
        let mut synced = renewed.clone();
        synced.claim_host = Some("01ARZ3NDEKTSV4RRFFQ69G5FZZ".into());
        assert_eq!(
            crate::ApiTicket::from(&synced).claim_origin,
            Some(ClaimOrigin::Remote)
        );
        assert_eq!(
            crate::TicketRow::from(&synced).claim_origin,
            Some(ClaimOrigin::Remote)
        );
        // A claim written before hosts were recorded is truthfully unknown.
        synced.claim_host = None;
        assert_eq!(crate::ApiTicket::from(&synced).claim_origin, None);

        let released = release(&store, &t.id, ts("2026-10-15T00:03:00Z"), "w1", false).unwrap();
        assert_eq!(released.claim_host, None);
        assert_eq!(crate::ApiTicket::from(&released).claim_origin, None);
        assert_eq!(
            released.claim_history.last().unwrap().kind,
            ClaimEventKind::Release
        );
        // Reclaim after release records the host again (empty then refill).
        let again = claim(
            &store,
            &t.id,
            &ts("2026-10-15T00:04:00Z"),
            ts("2026-10-15T00:34:00Z"),
            "w2",
            None,
        )
        .unwrap();
        assert_eq!(again.claim_host.as_deref(), Some(local.as_str()));
        // The field survives a write and read of the ticket file.
        assert_eq!(
            store.read_ticket(&t.id).unwrap().claim_host.as_deref(),
            Some(local.as_str())
        );
    }

    #[test]
    fn hs2_9fphwy_create_records_the_creator_once_and_edits_keep_it() {
        let (_dir, store) = store();
        let unknown = titled(&store, "No creator");
        assert_eq!(store.read_ticket(&unknown.id).unwrap().created_by, None);

        let ai = hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("claude-1".into()),
            on_behalf_of: None,
        };
        let created = create_by(
            &store,
            Ulid::new(),
            "HS",
            ts("2026-10-15T00:00:00Z"),
            NewTicket {
                title: "Filed by an agent".into(),
                ..Default::default()
            },
            Some(ai.clone()),
        )
        .unwrap();
        assert_eq!(created.created_by, Some(ai.clone()));
        assert_eq!(
            store.read_ticket(&created.id).unwrap().created_by,
            Some(ai.clone())
        );

        // A later human edit is not a creation: the recorded creator stays.
        let edited = update(
            &store,
            &created.id,
            ts("2026-10-15T01:00:00Z"),
            TicketPatch {
                title: Some("Retitled by a person".into()),
                actor: Some(hotsheet_model::NoteActor {
                    role: hotsheet_model::AttachmentActorRole::Human,
                    id: None,
                    on_behalf_of: None,
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(edited.created_by, Some(ai));
    }

    #[test]
    fn hs2_18qfj5_serverless_query_filters_ai_creator_before_limit() {
        let (_dir, store) = store();
        titled(&store, "Unknown creator");
        for (title, role) in [
            ("Human creator", hotsheet_model::AttachmentActorRole::Human),
            ("AI creator", hotsheet_model::AttachmentActorRole::Ai),
        ] {
            create_by(
                &store,
                Ulid::new(),
                "HS",
                ts("2026-10-15T00:00:00Z"),
                NewTicket {
                    title: title.into(),
                    ..Default::default()
                },
                Some(hotsheet_model::NoteActor {
                    role,
                    id: None,
                    on_behalf_of: None,
                }),
            )
            .unwrap();
        }
        let ai = query(
            &store,
            &TicketQuery {
                ai_created: Some(true),
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ai.len(), 1);
        assert_eq!(ai[0].title, "AI creator");
        let other = query(
            &store,
            &TicketQuery {
                ai_created: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(other.len(), 2);
    }

    #[test]
    fn hs2_bzq5v6_ai_for_human_tickets_store_their_principal_and_are_not_ai_created() {
        let (_dir, store) = store();
        let creator = |on_behalf_of| hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("claude-1".into()),
            on_behalf_of,
        };
        let mut ids = Vec::new();
        for (title, on_behalf_of) in [
            (
                "Requested by a person",
                Some(hotsheet_model::OnBehalfOf::Human),
            ),
            ("Filed by the agent", None),
        ] {
            let created = create_by(
                &store,
                Ulid::new(),
                "HS",
                ts("2026-12-08T00:00:00Z"),
                NewTicket {
                    title: title.into(),
                    ..Default::default()
                },
                Some(creator(on_behalf_of)),
            )
            .unwrap();
            assert_eq!(
                store.read_ticket(&created.id).unwrap().created_by,
                Some(creator(on_behalf_of))
            );
            ids.push(created.id);
        }
        let titles = |ai_created| {
            query(
                &store,
                &TicketQuery {
                    ai_created: Some(ai_created),
                    ..Default::default()
                },
            )
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect::<Vec<_>>()
        };
        assert_eq!(titles(true), vec!["Filed by the agent".to_owned()]);
        assert_eq!(titles(false), vec!["Requested by a person".to_owned()]);
        let now = time::OffsetDateTime::now_utc();
        let for_human = store.read_ticket(&ids[0]).unwrap();
        let agent = store.read_ticket(&ids[1]).unwrap();
        assert!(!lifecycle_facts(&for_human, now).ai_created);
        assert!(lifecycle_facts(&agent, now).ai_created);
    }

    #[test]
    fn hs2_nnswds_handoff_publication_rejects_intervening_notes_and_expired_claims() {
        let (_dir, store) = store();
        let ticket = titled(&store, "Synthetic handoff");
        let claimed = claim(
            &store,
            &ticket.id,
            &ts("2026-10-16T00:00:00Z"),
            ts("2026-10-16T00:10:00Z"),
            "worker",
            None,
        )
        .unwrap();
        let attempt = claimed
            .claim_history
            .iter()
            .find(|event| event.kind == ClaimEventKind::Claim)
            .unwrap()
            .id;
        let mut ready = claimed;
        ready.started_phase = Some(StartedPhase::InitialTesting);
        ready.updated_at = ts("2026-10-16T00:01:00Z");
        store.write_ticket_committing(&ready).unwrap();
        let snapshot = ready.updated_at.clone();
        add_note(
            &store,
            &ticket.id,
            Ulid::new(),
            ts("2026-10-16T00:02:00Z"),
            NoteKind::Regular,
            "Synthetic instruction changed during preflight".into(),
        )
        .unwrap();
        assert!(matches!(
            publish_handoff_note(
                &store,
                &ticket.id,
                HandoffPublication {
                    note_id: Ulid::new(),
                    now: ts("2026-10-16T00:03:00Z"),
                    worker: "worker",
                    claim_attempt: &attempt,
                    reviewed_updated_at: &snapshot,
                    text: "## Findings handoff\nSynthetic result".into(),
                },
            ),
            Err(OpError::StaleHandoff(_))
        ));
        let current = store.read_ticket(&ticket.id).unwrap();
        assert_eq!(current.claimed_by.as_deref(), Some("worker"));
        assert_eq!(
            current.notes.last().unwrap().text,
            "Synthetic instruction changed during preflight"
        );
        assert!(matches!(
            publish_handoff_note(
                &store,
                &ticket.id,
                HandoffPublication {
                    note_id: Ulid::new(),
                    now: ts("2026-10-16T00:10:00Z"),
                    worker: "worker",
                    claim_attempt: &attempt,
                    reviewed_updated_at: &current.updated_at,
                    text: "## Findings handoff\nSynthetic result".into(),
                },
            ),
            Err(OpError::StaleHandoff(_))
        ));
        let published = publish_handoff_note(
            &store,
            &ticket.id,
            HandoffPublication {
                note_id: Ulid::new(),
                now: ts("2026-10-16T00:04:00Z"),
                worker: "worker",
                claim_attempt: &attempt,
                reviewed_updated_at: &current.updated_at,
                text: "## Findings handoff\nSynthetic result".into(),
            },
        )
        .unwrap();
        assert_eq!(published.notes.len(), current.notes.len() + 1);
        assert!(published.claimed_by.is_none());
        assert_eq!(
            published.claim_history.last().unwrap().kind,
            ClaimEventKind::Release
        );
    }

    /// HS2-AZ15GA: a link advances planned to created without duplicating, an equal or
    /// older report writes nothing, and removal is idempotent.
    #[test]
    fn hs2_az15ga_orchestration_link_upsert_advances_and_never_regresses() {
        use hotsheet_model::{OrchestrationLink, OrchestrationRelation as R};
        let (_dir, store) = store();
        let source = titled(&store, "Orchestration ticket");
        let link = |native: Option<&str>, relation, operation: Option<&str>| OrchestrationLink {
            target_id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
            connection_id: "target-source".into(),
            native_id: native.map(Into::into),
            relation,
            operation_id: operation.map(Into::into),
        };
        let planned = upsert_orchestration_link(
            &store,
            &source.id,
            link(None, R::Planned, Some("op-1")),
            ts("2026-10-15T01:00:00Z"),
        )
        .unwrap();
        assert_eq!(
            planned.orchestration_links,
            vec![link(None, R::Planned, Some("op-1"))]
        );
        assert_eq!(planned.updated_at, ts("2026-10-15T01:00:00Z"));
        let path = store.ticket_path(&source.id);
        let bytes = std::fs::read(&path).unwrap();
        // The same report again changes neither the file nor the timestamp.
        let repeated = upsert_orchestration_link(
            &store,
            &source.id,
            link(None, R::Planned, Some("op-1")),
            ts("2026-10-15T02:00:00Z"),
        )
        .unwrap();
        assert_eq!(repeated.updated_at, ts("2026-10-15T01:00:00Z"));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let created = upsert_orchestration_link(
            &store,
            &source.id,
            link(Some("42"), R::Created, Some("op-1")),
            ts("2026-10-15T03:00:00Z"),
        )
        .unwrap();
        assert_eq!(
            created.orchestration_links,
            vec![link(Some("42"), R::Created, Some("op-1"))]
        );
        // A late planned or observed report for the same ticket cannot move it back.
        for late in [
            link(None, R::Planned, Some("op-1")),
            link(Some("42"), R::Observed, None),
        ] {
            let after =
                upsert_orchestration_link(&store, &source.id, late, ts("2026-10-15T04:00:00Z"))
                    .unwrap();
            assert_eq!(after.orchestration_links, created.orchestration_links);
            assert_eq!(after.updated_at, ts("2026-10-15T03:00:00Z"));
        }
        // A different target ticket is a second link.
        let two = upsert_orchestration_link(
            &store,
            &source.id,
            link(Some("43"), R::Observed, None),
            ts("2026-10-15T05:00:00Z"),
        )
        .unwrap();
        assert_eq!(two.orchestration_links.len(), 2);
        let removed = remove_orchestration_link(
            &store,
            &source.id,
            &link(None, R::Observed, Some("op-1")),
            ts("2026-10-15T06:00:00Z"),
        )
        .unwrap();
        assert_eq!(
            removed.orchestration_links,
            vec![link(Some("43"), R::Observed, None)]
        );
        let again = remove_orchestration_link(
            &store,
            &source.id,
            &link(Some("42"), R::Observed, None),
            ts("2026-10-15T07:00:00Z"),
        )
        .unwrap();
        assert_eq!(again.updated_at, ts("2026-10-15T06:00:00Z"));
        // The stored file reads back with the same links.
        assert_eq!(
            store.read_ticket(&source.id).unwrap().orchestration_links,
            removed.orchestration_links
        );
    }

    #[test]
    fn hs2_2z11a5_follow_up_link_is_idempotent_and_separate_from_blockers() {
        let (_dir, store) = store();
        let source = titled(&store, "Source");
        let target = titled(&store, "Follow-up");
        let reference = ProjectTicketRef {
            project_id: "project".into(),
            connection_id: crate::git_connection_id(&store),
            native_id: target.id.to_string(),
        };
        add_follow_up(
            &store,
            &source.id,
            reference.clone(),
            ts("2026-10-15T01:00:00Z"),
        )
        .unwrap();
        let repeated = add_follow_up(
            &store,
            &source.id,
            reference.clone(),
            ts("2026-10-15T02:00:00Z"),
        )
        .unwrap();
        assert_eq!(repeated.follow_ups, vec![reference]);
        assert!(repeated.blocked_by.is_empty());
        assert_eq!(repeated.updated_at, ts("2026-10-15T01:00:00Z"));
    }

    /// Rewrite a ticket file's `slug:` frontmatter line verbatim.
    fn set_slug_line(store: &FsStore, id: &Ulid, line: &str) {
        let path = store.ticket_path(id);
        let text = std::fs::read_to_string(&path).unwrap();
        let rewritten = text
            .lines()
            .map(|l| if l.starts_with("slug:") { line } else { l })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, rewritten + "\n").unwrap();
    }

    #[test]
    fn slug_resolution_is_case_insensitive_and_matches_the_full_parse() {
        let (_dir, store) = store();
        let wanted = titled(&store, "wanted");
        titled(&store, "other");
        let found = resolve(&store, &wanted.slug.to_lowercase())
            .unwrap()
            .unwrap();
        assert_eq!(found, store.read_ticket(&wanted.id).unwrap());
        assert!(resolve(&store, "HS-ZZZZZZ").unwrap().is_none());
    }

    #[test]
    fn slug_prefilter_parses_any_line_it_cannot_compare_exactly() {
        // HS2-ZXFNE6: the frontmatter pre-filter may skip only a file whose plain slug
        // token differs; a quoted or commented line goes to the real parser.
        let (_dir, store) = store();
        let quoted = titled(&store, "quoted");
        let commented = titled(&store, "commented");
        set_slug_line(&store, &quoted.id, "slug: \"HS-QUOTED\"");
        set_slug_line(&store, &commented.id, "slug: HS-NOTED # trailing comment");
        assert_eq!(resolve(&store, "hs-quoted").unwrap().unwrap().id, quoted.id);
        assert_eq!(
            resolve(&store, "HS-NOTED").unwrap().unwrap().id,
            commented.id
        );
    }

    #[test]
    fn duplicate_slugs_resolve_to_the_lowest_ulid() {
        let (_dir, store) = store();
        let first = titled(&store, "first");
        let second = titled(&store, "second");
        let (low, high) = if first.id < second.id {
            (first, second)
        } else {
            (second, first)
        };
        let mut copy = store.read_ticket(&high.id).unwrap();
        copy.slug = low.slug.clone();
        store.write_ticket(&copy).unwrap();
        assert_eq!(resolve(&store, &low.slug).unwrap().unwrap().id, low.id);
    }

    /// HS2-CHH28E: a blocker that already depends on the target, directly or through other
    /// blockers, is refused on every surface; a missing link ends its branch, and an
    /// already-cyclic store still terminates.
    #[test]
    fn hs2_chh28e_blocker_cycles_are_refused_through_the_resolver() {
        let (_dir, store) = store();
        let a = titled(&store, "a");
        let b = titled(&store, "b");
        let c = titled(&store, "c");
        let block = |id: &Ulid, on: Vec<Ulid>| {
            update(
                &store,
                id,
                ts("2026-10-15T00:01:00Z"),
                TicketPatch {
                    blocked_by: Some(on),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        // b waits on a; a cannot then wait on b.
        block(&b.id, vec![a.id]);
        let direct = resolve_blockers(&store, Some(&a.id), std::slice::from_ref(&b.slug));
        assert!(
            matches!(&direct, Err(OpError::BlockerCycle { blocker, target }) if *blocker == b.slug && *target == a.slug),
            "{direct:?}"
        );
        assert_eq!(
            direct.unwrap_err().to_string(),
            format!(
                "{} already depends on {}, so it cannot also block {} (dependency cycle)",
                b.slug, a.slug, a.slug
            )
        );
        // c waits on b, which waits on a: a cannot wait on c either.
        block(&c.id, vec![b.id]);
        assert!(matches!(
            resolve_blockers(&store, Some(&a.id), std::slice::from_ref(&c.slug)),
            Err(OpError::BlockerCycle { blocker, .. }) if blocker == c.slug
        ));
        // Unrelated directions stay allowed, and create-time (no target) never walks.
        assert_eq!(
            resolve_blockers(&store, Some(&c.id), std::slice::from_ref(&a.slug)).unwrap(),
            vec![a.id]
        );
        assert_eq!(
            resolve_blockers(&store, None, std::slice::from_ref(&c.slug)).unwrap(),
            vec![c.id]
        );
        // A blocker whose chain names a ticket that no longer resolves is not a cycle.
        let missing = Ulid::new();
        let mut asked = Vec::new();
        let mut d = titled(&store, "d");
        d.blocked_by = vec![missing];
        let ids = resolve_blockers_with(Some(&a.id), &["d".into()], |needle| {
            asked.push(needle.to_string());
            Ok((needle == "d").then(|| d.clone()))
        })
        .unwrap();
        assert_eq!(ids, vec![d.id]);
        assert_eq!(asked, vec!["d".to_string(), missing.to_string()]);
        // A store that already holds a cycle (written by an older client) still terminates.
        let mut e = titled(&store, "e");
        let mut f = titled(&store, "f");
        e.blocked_by = vec![f.id];
        f.blocked_by = vec![e.id];
        let (e2, f2) = (e.clone(), f.clone());
        let ids = resolve_blockers_with(Some(&a.id), &["e".into()], move |needle| {
            Ok(if needle == "e" || needle == e2.id.to_string() {
                Some(e2.clone())
            } else if needle == f2.id.to_string() {
                Some(f2.clone())
            } else {
                None
            })
        })
        .unwrap();
        assert_eq!(ids, vec![e.id]);
    }

    #[test]
    fn a_corrupt_file_fails_only_the_lookup_of_its_own_slug() {
        // HS2-ZXFNE6: the old full-parse walk failed every slug lookup when any one file
        // was corrupt (HS2-PRVPCQ); now only a lookup that may target that file fails.
        let (_dir, store) = store();
        let healthy = titled(&store, "healthy");
        let broken = titled(&store, "broken");
        let path = store.ticket_path(&broken.id);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("<!-- hotsheet:body:end -->", "")).unwrap();
        assert!(
            store.read_ticket(&broken.id).is_err(),
            "fixture must be corrupt"
        );
        assert_eq!(
            resolve(&store, &healthy.slug).unwrap().unwrap().id,
            healthy.id
        );
        assert!(resolve(&store, &broken.slug).is_err());
        assert!(resolve(&store, "HS-ZZZZZZ").unwrap().is_none());
    }

    #[test]
    fn blocker_references_resolve_through_the_injected_resolver() {
        // HS2-HEKMKH: callers holding an index pass their resolver; the walk never runs.
        let (_dir, store) = store();
        let target = titled(&store, "target");
        let blocker = titled(&store, "blocker");
        let mut asked = Vec::new();
        let ids = resolve_blockers_with(
            Some(&target.id),
            &[
                blocker.slug.to_lowercase(),
                blocker.id.to_string(),
                blocker.slug.clone(),
            ],
            |needle| {
                asked.push(needle.to_string());
                Ok(Some(blocker.clone()))
            },
        )
        .unwrap();
        assert_eq!(ids, vec![blocker.id]);
        assert_eq!(asked.len(), 3);

        let self_block = resolve_blockers_with(Some(&target.id), &["x".into()], |_| {
            Ok(Some(target.clone()))
        });
        assert!(matches!(self_block, Err(OpError::SelfBlock(slug)) if slug == target.slug));
        let unknown = resolve_blockers_with(None, &["HS-NOSUCH".into()], |_| Ok(None));
        assert!(matches!(unknown, Err(OpError::UnknownTicket(n)) if n == "HS-NOSUCH"));
        let failed = resolve_blockers_with(None, &["HS-BROKEN".into()], |_| {
            Err(StoreError::Git("index lookup failed".into()))
        });
        assert!(failed.is_err());
        // The store-walk wrapper keeps its behavior.
        assert_eq!(
            resolve_blockers(
                &store,
                Some(&target.id),
                std::slice::from_ref(&blocker.slug)
            )
            .unwrap(),
            vec![blocker.id]
        );
        assert!(
            resolve_blockers_with(None, &[], |_| unreachable!())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn human_cannot_rewrite_an_ai_feedback_needed_prompt() {
        // HS2-MB2Q10: a reply overwrote the AI prompt; replies must be new notes.
        let (_dir, store) = store();
        let ticket = create(
            &store,
            Ulid::new(),
            "HS",
            ts("2026-10-14T00:00:00Z"),
            NewTicket {
                title: "needs feedback".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let actor = |role| hotsheet_model::NoteActor {
            role,
            id: Some("someone".into()),
            on_behalf_of: None,
        };
        let note_id = Ulid::new();
        add_note_with_metadata(
            &store,
            &ticket.id,
            note_id,
            ts("2026-10-14T00:01:00Z"),
            NoteKind::FeedbackNeeded,
            NoteMetadataInput {
                actor: Some(actor(hotsheet_model::AttachmentActorRole::Ai)),
                ..Default::default()
            },
            "Which token should I use?".into(),
        )
        .unwrap();
        let edit = |role, text: &str| {
            edit_note_with_metadata(
                &store,
                &ticket.id,
                &note_id,
                ts("2026-10-14T00:02:00Z"),
                NoteEditInput {
                    text: Some(text.into()),
                    actor: Some(actor(role)),
                    ..Default::default()
                },
            )
        };
        let refused = edit(hotsheet_model::AttachmentActorRole::Human, "token stored").unwrap_err();
        assert!(matches!(refused, StoreError::FeedbackNoteEdit(_)));
        let read = store.read_ticket(&ticket.id).unwrap();
        assert_eq!(read.notes[0].text, "Which token should I use?");
        assert!(!read.notes[0].human_edited);
        // An unchanged human save is a no-op, and the AI may still revise its own prompt.
        edit(
            hotsheet_model::AttachmentActorRole::Human,
            "Which token should I use?",
        )
        .unwrap();
        let revised = edit(
            hotsheet_model::AttachmentActorRole::Ai,
            "Which PAT should I use?",
        )
        .unwrap();
        assert_eq!(revised.notes[0].text, "Which PAT should I use?");
        assert_eq!(revised.notes[0].kind, NoteKind::FeedbackNeeded);
        // HS2-ZXGEFE: an explicit human edit of the prompt is allowed, keeps the prompt a
        // FEEDBACK NEEDED note, and records the human edit; the refusal returns without it.
        let explicit = edit_note_with_metadata(
            &store,
            &ticket.id,
            &note_id,
            ts("2026-10-14T00:03:00Z"),
            NoteEditInput {
                text: Some("Which PAT should I use for the Jira site?".into()),
                actor: Some(actor(hotsheet_model::AttachmentActorRole::Human)),
                allow_feedback_prompt_edit: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            explicit.notes[0].text,
            "Which PAT should I use for the Jira site?"
        );
        assert_eq!(explicit.notes[0].kind, NoteKind::FeedbackNeeded);
        assert!(explicit.notes[0].human_edited);
        assert_eq!(
            explicit.notes[0].actor.as_ref().map(|actor| actor.role),
            Some(hotsheet_model::AttachmentActorRole::Ai)
        );
        let refused_again =
            edit(hotsheet_model::AttachmentActorRole::Human, "token stored").unwrap_err();
        assert!(matches!(refused_again, StoreError::FeedbackNoteEdit(_)));
    }

    #[test]
    fn final_testing_releases_worker_without_reentering_claim_next() {
        let (_dir, store) = store();
        let first = create(
            &store,
            Ulid::new(),
            "HS",
            ts("2026-10-06T00:00:00Z"),
            NewTicket {
                title: "CI pending".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        let second = create(
            &store,
            Ulid::new(),
            "HS",
            ts("2026-10-06T00:00:01Z"),
            NewTicket {
                title: "Next task".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        let claimed = claim_with_eta(
            &store,
            &first.id,
            &ts("2026-10-06T00:01:00Z"),
            ts("2026-10-06T00:31:00Z"),
            "worker",
            None,
            None,
        )
        .unwrap();
        assert_eq!(claimed.started_phase, Some(StartedPhase::Analyzing));
        let testing = update(
            &store,
            &first.id,
            ts("2026-10-06T00:02:00Z"),
            TicketPatch {
                started_phase: Some(Some(StartedPhase::FinalTesting)),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(testing.status, Status::Started);
        let released = release(
            &store,
            &first.id,
            ts("2026-10-06T00:03:00Z"),
            "worker",
            false,
        )
        .unwrap();
        assert_eq!(released.started_phase, Some(StartedPhase::FinalTesting));
        assert!(released.claimed_by.is_none());

        let next = claim_next_with_eta(
            &store,
            &ts("2026-10-06T00:04:00Z"),
            ts("2026-10-06T00:34:00Z"),
            "worker",
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(next.id, second.id);
        let resumed = claim_with_eta(
            &store,
            &first.id,
            &ts("2026-10-06T00:05:00Z"),
            ts("2026-10-06T00:35:00Z"),
            "ci-worker",
            None,
            None,
        )
        .unwrap();
        assert_eq!(resumed.started_phase, Some(StartedPhase::FinalTesting));
        let done = update(
            &store,
            &first.id,
            ts("2026-10-06T00:06:00Z"),
            TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(done.started_phase, None);
        assert!(done.claimed_by.is_none());
    }

    fn trashed(store: &FsStore, title: &str, prior: Status, deleted_at: &str) -> Ticket {
        let ticket = create(
            store,
            Ulid::new(),
            "HS",
            ts("2026-07-01T00:00:00Z"),
            NewTicket {
                title: title.into(),
                ..Default::default()
            },
        )
        .unwrap();
        for (status, at) in [
            (prior, "2026-07-02T00:00:00Z"),
            (Status::Deleted, deleted_at),
        ] {
            if status != Status::NotStarted {
                update(
                    store,
                    &ticket.id,
                    ts(at),
                    TicketPatch {
                        status: Some(status),
                        ..Default::default()
                    },
                )
                .unwrap();
            }
        }
        store.read_ticket(&ticket.id).unwrap()
    }

    #[test]
    fn store_read_bound_fails_implicit_overflow_and_flags_explicit_truncation() {
        assert_eq!(
            StoreReadBound::new(Some(STORE_READ_MAX_ROWS + 1)),
            Err(StoreReadBoundError::LimitTooLarge)
        );
        let implicit = StoreReadBound::new(None).unwrap();
        assert_eq!(implicit.fetch_limit(), STORE_READ_MAX_ROWS + 1);
        let mut rows = vec![0; STORE_READ_MAX_ROWS];
        assert_eq!(implicit.finish(&mut rows), Ok(false));
        rows.push(0);
        assert_eq!(
            implicit.finish(&mut rows),
            Err(StoreReadBoundError::TooManyRows)
        );
        let explicit = StoreReadBound::new(Some(2)).unwrap();
        assert_eq!(explicit.fetch_limit(), 3);
        let mut rows = vec![1, 2, 3];
        assert_eq!(explicit.finish(&mut rows), Ok(true));
        assert_eq!(rows, [1, 2]);
        let mut rows = vec![1, 2];
        assert_eq!(explicit.finish(&mut rows), Ok(false));
        let zero = StoreReadBound::new(Some(0)).unwrap();
        let mut rows = vec![1];
        assert_eq!(zero.finish(&mut rows), Ok(true));
        assert!(rows.is_empty());
        assert!(
            StoreReadBoundError::TooManyRows
                .to_string()
                .contains("page_after")
        );
    }

    #[test]
    fn not_working_reopens_every_finished_lifecycle_status_with_context() {
        for status in [Status::Completed, Status::Verified, Status::Archive] {
            let (_dir, store) = store();
            let created = create(
                &store,
                Ulid::new(),
                "HS",
                ts("2026-09-15T00:00:00Z"),
                NewTicket {
                    title: "Needs another attempt".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            let mut ticket = update(
                &store,
                &created.id,
                ts("2026-09-15T01:00:00Z"),
                TicketPatch {
                    status: Some(status),
                    ..Default::default()
                },
            )
            .unwrap();
            prepare_not_working(
                &mut ticket,
                ts("2026-09-15T02:00:00Z"),
                Some((Ulid::new(), "regressed".into())),
                false,
                Some("Brian"),
            )
            .unwrap();
            assert_eq!(ticket.status, Status::NotStarted);
            assert!(ticket.up_next);
            assert!(ticket.completed_at.is_none());
            assert!(ticket.verified_at.is_none());
            assert!(
                ticket
                    .notes
                    .iter()
                    .any(|note| note.text == "Not working: regressed")
            );
        }
    }

    #[test]
    fn restore_returns_a_trashed_ticket_to_its_recorded_prior_status() {
        let (_d, store) = store();
        let ticket = trashed(&store, "Oops", Status::Started, "2026-07-03T00:00:00Z");
        assert_eq!(deleted_since(&ticket).as_str(), "2026-07-03T00:00:00Z");

        let restored = restore(&store, &ticket.id, ts("2026-07-04T00:00:00Z")).unwrap();
        assert_eq!(restored.status, Status::Started);
        assert_eq!(
            restored
                .notes
                .iter()
                .rev()
                .nth(1)
                .map(|note| note.text.as_str()),
            Some("Status changed from Deleted to Started")
        );
        assert_eq!(
            restored.notes.last().map(|note| note.text.as_str()),
            Some("Started phase changed from Unspecified to Analyzing")
        );
        // Restoring is only meaningful from Trash, and a second restore is rejected.
        assert!(matches!(
            restore(&store, &ticket.id, ts("2026-07-05T00:00:00Z")),
            Err(OpError::NotInTrash(Status::Started))
        ));

        // Deleted again from a different status: the most recent deletion wins.
        update(
            &store,
            &ticket.id,
            ts("2026-07-06T00:00:00Z"),
            TicketPatch {
                status: Some(Status::Backlog),
                ..Default::default()
            },
        )
        .unwrap();
        update(
            &store,
            &ticket.id,
            ts("2026-07-07T00:00:00Z"),
            TicketPatch {
                status: Some(Status::Deleted),
                ..Default::default()
            },
        )
        .unwrap();
        let again = restore(&store, &ticket.id, ts("2026-07-08T00:00:00Z")).unwrap();
        assert_eq!(again.status, Status::Backlog);
    }

    #[test]
    fn restore_without_a_recorded_prior_status_returns_to_not_started() {
        let (_d, store) = store();
        let mut legacy = trashed(&store, "Legacy", Status::Completed, "2026-07-03T00:00:00Z");
        legacy.notes.clear();
        store.write_ticket(&legacy).unwrap();
        assert_eq!(deleted_since(&legacy), &legacy.updated_at);
        let restored = restore(&store, &legacy.id, ts("2026-07-04T00:00:00Z")).unwrap();
        assert_eq!(restored.status, Status::NotStarted);
    }

    #[test]
    fn trash_due_for_purge_previews_without_removing() {
        let (_d, store) = store();
        let old = trashed(&store, "Old", Status::NotStarted, "2026-07-01T12:00:00Z");
        let recent = trashed(&store, "Recent", Status::NotStarted, "2026-07-20T00:00:00Z");
        let now = ts("2026-08-01T00:00:00Z");
        let ids = |days| {
            trash_due_for_purge(&store, &now, days)
                .unwrap()
                .into_iter()
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(30), vec![old.id]);
        let mut both = ids(7);
        both.sort();
        let mut expected = vec![old.id, recent.id];
        expected.sort();
        assert_eq!(both, expected);
        assert!(ids(60).is_empty());
        // Previewing never removes anything.
        assert!(store.read_ticket(&old.id).is_ok());
        assert!(store.read_ticket(&recent.id).is_ok());
    }

    #[test]
    fn purge_trash_removes_only_tickets_past_retention() {
        let (_d, store) = store();
        let old = trashed(&store, "Old", Status::NotStarted, "2026-07-01T12:00:00Z");
        let recent = trashed(&store, "Recent", Status::NotStarted, "2026-07-20T00:00:00Z");
        let kept = create(
            &store,
            Ulid::new(),
            "HS",
            ts("2026-06-01T00:00:00Z"),
            NewTicket {
                title: "Active".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store
            .write_attachment(
                &old.id,
                Ulid::new(),
                ts("2026-07-01T13:00:00Z"),
                "evidence.txt",
                b"proof",
            )
            .unwrap();
        assert!(store.attachment_dir(&old.id).exists());

        let now = ts("2026-08-01T00:00:00Z");
        let purged = purge_trash(&store, &now, TRASH_RETENTION_DAYS).unwrap();
        assert_eq!(
            purged.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![old.id]
        );
        assert!(!store.ticket_path(&old.id).exists());
        assert!(!store.attachment_dir(&old.id).exists());
        assert!(store.read_ticket(&recent.id).is_ok());
        assert!(store.read_ticket(&kept.id).is_ok());
        // Idempotent: a second sweep has nothing left past retention.
        assert!(
            purge_trash(&store, &now, TRASH_RETENTION_DAYS)
                .unwrap()
                .is_empty()
        );
        // A zero-day sweep empties Trash but never touches active tickets.
        let emptied = purge_trash(&store, &now, 0).unwrap();
        assert_eq!(
            emptied.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![recent.id]
        );
        assert!(store.read_ticket(&kept.id).is_ok());
    }

    #[test]
    fn new_ticket_title_shorthand_extracts_only_valid_leading_tags() {
        let normalized = normalize_new_ticket_input(NewTicket {
            title: "  [client] [Needs Review] Fix selection [literal]  ".into(),
            tags: vec!["client".into(), "existing".into()],
            ..Default::default()
        });
        assert_eq!(normalized.title, "Fix selection [literal]");
        assert_eq!(normalized.tags, ["client", "existing", "Needs-Review"]);

        let escaped = normalize_new_ticket_input(NewTicket {
            title: r"\[client] Literal title".into(),
            ..Default::default()
        });
        assert_eq!(escaped.title, "[client] Literal title");
        assert!(escaped.tags.is_empty());

        let malformed = normalize_new_ticket_input(NewTicket {
            title: "[client] [] stays literal".into(),
            ..Default::default()
        });
        assert_eq!(malformed.title, "[] stays literal");
        assert_eq!(malformed.tags, ["client"]);

        let all_tag = normalize_new_ticket_input(NewTicket {
            title: "[client] [server]".into(),
            ..Default::default()
        });
        assert_eq!(all_tag.title, "[client] [server]");
        assert!(all_tag.tags.is_empty());

        let embedded = normalize_new_ticket_input(NewTicket {
            title: "Fix [client] selection".into(),
            ..Default::default()
        });
        assert_eq!(embedded.title, "Fix [client] selection");
        assert!(embedded.tags.is_empty());
    }

    #[test]
    fn create_persists_normalized_title_shorthand() {
        let (_d, store) = store();
        let created = create(
            &store,
            Ulid::new(),
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "[client] [Needs Review] Fix selection".into(),
                category: "bug".into(),
                tags: vec!["client".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(created.title, "Fix selection");
        assert_eq!(created.tags, ["client", "Needs-Review"]);
        let persisted = store.read_ticket(&created.id).unwrap();
        assert_eq!(persisted.title, created.title);
        assert_eq!(persisted.tags, created.tags);
    }

    #[test]
    fn attachment_filename_globs_are_case_insensitive_and_anchor_when_requested() {
        assert!(filename_glob_matches("*.PNG", "server-details-narrow.png"));
        assert!(filename_glob_matches(
            "details",
            "server-details-narrow.png"
        ));
        assert!(filename_glob_matches(
            "server*png",
            "server-details-narrow.png"
        ));
        assert!(!filename_glob_matches(
            "details*",
            "server-details-narrow.png"
        ));
        assert!(!filename_glob_matches("*.svg", "server-details-narrow.png"));
    }

    /// HS2-QZCX05: the last part anchors at the end of the name, not at its first
    /// occurrence, so globs behave like SQL `LIKE` with `*` as `%`.
    #[test]
    fn hs2_qzcx05_globs_anchor_the_last_part_at_the_end() {
        for (pattern, name, expected) in [
            ("*o", "photo", true),
            ("*.png", "shot.png.png", true),
            ("p*o", "photo", true),
            ("ph*t*o", "photo", true),
            ("*", "anything", true),
            ("**", "", true),
            ("photo*", "photo", true),
            ("*photo", "photo", true),
            ("*o*o", "photo", true),
            ("pho*oto", "photo", false),
            ("*x", "photo", false),
            ("p*", "xphoto", false),
            ("*.PNG", "SHOT.png", true),
            ("Ä*", "äpfel.png", true),
            ("a_c*", "abc.png", false),
            ("a_c*", "a_c.png", true),
            ("to", "photo", true),
        ] {
            assert_eq!(
                filename_glob_matches(pattern, name),
                expected,
                "{pattern} vs {name}"
            );
        }
    }

    #[test]
    fn query_limit_caps_after_sort() {
        let (_d, store) = store();
        for i in 0..5 {
            create(
                &store,
                Ulid::new(),
                "HS",
                ts("2026-08-19T00:00:00Z"),
                NewTicket {
                    title: format!("t{i}"),
                    category: "task".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let all = query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(all.len(), 5);

        let capped = query(
            &store,
            &TicketQuery {
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(capped.len(), 2);
        // The cap is applied after sort, so it's the first two by the sort key (id),
        // not an arbitrary two.
        assert_eq!(&capped[..], &all[..2]);

        // A limit larger than the result set is a no-op, not an error.
        let over = query(
            &store,
            &TicketQuery {
                limit: Some(99),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(over.len(), 5);
    }

    #[test]
    fn keyset_paging_walks_the_whole_store_without_gaps_or_overlap() {
        let (_d, store) = store();
        for i in 0..7 {
            create(
                &store,
                Ulid::new(),
                "HS",
                ts("2026-08-19T00:00:00Z"),
                NewTicket {
                    title: format!("t{i}"),
                    category: "task".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let all = query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(all.len(), 7);

        // Page through in chunks of 3 using the last row's id as the next cursor, and
        // reassemble — it must equal the single-shot sorted list exactly (no gaps, no dupes).
        let mut paged: Vec<Ulid> = Vec::new();
        let mut cursor: Option<Ulid> = None;
        loop {
            let page = query(
                &store,
                &TicketQuery {
                    limit: Some(3),
                    page_after: cursor,
                    ..Default::default()
                },
            )
            .unwrap();
            if page.is_empty() {
                break;
            }
            cursor = Some(page.last().unwrap().id);
            paged.extend(page.iter().map(|t| t.id));
        }
        assert_eq!(paged, all.iter().map(|t| t.id).collect::<Vec<_>>());

        // The cursor is strictly exclusive: page_after the last row yields nothing.
        let after_last = query(
            &store,
            &TicketQuery {
                page_after: Some(all.last().unwrap().id),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(after_last.is_empty());

        // A stale cursor (a ULID not in the store) yields an empty page, not the whole list.
        let stale = query(
            &store,
            &TicketQuery {
                page_after: Some(Ulid::new()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(stale.is_empty());
    }

    #[test]
    fn blocked_by_resolve_set_clear_and_reject() {
        let (_d, store) = store();
        let mk = |title: &str| {
            create(
                &store,
                Ulid::new(),
                "HS",
                ts("2026-08-21T00:00:00Z"),
                NewTicket {
                    title: title.into(),
                    category: "task".into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let a = mk("blocker");
        let b = mk("blocked");

        // resolve by slug + ULID, deduped, order preserved
        let ids =
            resolve_blockers(&store, Some(&b.id), &[a.slug.clone(), a.id.to_string()]).unwrap();
        assert_eq!(ids, vec![a.id]);

        // set via update, then read back off disk
        let set = update(
            &store,
            &b.id,
            ts("2026-08-21T00:01:00Z"),
            TicketPatch {
                blocked_by: Some(ids),
                blocked_reason: Some(Some("  Waiting for review  ".into())),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(set.blocked_by, vec![a.id]);
        assert_eq!(set.blocked_reason.as_deref(), Some("Waiting for review"));
        assert!(is_blocked(&set, &HashSet::new()));
        assert_eq!(store.read_ticket(&b.id).unwrap().blocked_by, vec![a.id]);

        // Some(vec![]) clears; None leaves unchanged
        let cleared = update(
            &store,
            &b.id,
            ts("2026-08-21T00:02:00Z"),
            TicketPatch {
                blocked_by: Some(vec![]),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(cleared.blocked_by.is_empty());
        assert_eq!(
            cleared.blocked_reason.as_deref(),
            Some("Waiting for review")
        );
        assert!(is_blocked(&cleared, &HashSet::from([a.id])));

        let reason_cleared = update(
            &store,
            &b.id,
            ts("2026-08-21T00:03:00Z"),
            TicketPatch {
                blocked_reason: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reason_cleared.blocked_reason, None);
        assert!(!is_blocked(&reason_cleared, &HashSet::new()));
        assert_eq!(store.read_ticket(&b.id).unwrap().blocked_reason, None);

        // unknown ticket + self-reference are rejected
        assert!(matches!(
            resolve_blockers(&store, Some(&b.id), &["HS-NOPE00".into()]),
            Err(OpError::UnknownTicket(_))
        ));
        assert!(matches!(
            resolve_blockers(&store, Some(&b.id), std::slice::from_ref(&b.slug)),
            Err(OpError::SelfBlock(_))
        ));
        // with no target (create-time), a self-reference can't be detected — allowed
        assert_eq!(
            resolve_blockers(&store, None, std::slice::from_ref(&b.slug)).unwrap(),
            vec![b.id]
        );
    }

    #[test]
    fn create_query_update_close_flow() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let t = create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "Fix flicker".into(),
                category: "bug".into(),
                tags: vec!["client-search".into()],
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(t.slug.starts_with("HS-"));

        // query with filters
        let q = TicketQuery {
            up_next_only: true,
            text: Some("FLICK".into()),
            ..Default::default()
        };
        assert_eq!(query(&store, &q).unwrap().len(), 1);
        assert_eq!(
            query(
                &store,
                &TicketQuery {
                    text: Some(t.slug.clone()),
                    ..Default::default()
                }
            )
            .unwrap()
            .len(),
            1
        );
        assert_eq!(
            query(
                &store,
                &TicketQuery {
                    text: Some("CLIENT-SEARCH".into()),
                    ..Default::default()
                }
            )
            .unwrap()
            .len(),
            1
        );
        assert!(
            query(
                &store,
                &TicketQuery {
                    status: Some(Status::Completed),
                    ..Default::default()
                }
            )
            .unwrap()
            .is_empty()
        );

        // update -> completed stamps completed_at
        let u = update(
            &store,
            &id,
            ts("2026-08-19T01:00:00Z"),
            TicketPatch {
                status: Some(Status::Completed),
                priority: Some(Priority::High),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(u.status, Status::Completed);
        assert!(u.completed_at.is_some());

        // close
        let c = close(
            &store,
            &id,
            ts("2026-08-19T02:00:00Z"),
            CloseReason::Completed,
            None,
        )
        .unwrap();
        assert_eq!(c.close_reason, Some(CloseReason::Completed));
        assert!(c.closed_at.is_some());
    }

    /// Transition matrix for the derived completion confidence (HS2-DWTJ43): scores
    /// across start, completion, verification, backlog, reopen, re-completion, a Not
    /// Working report, and unscored notes in between.
    #[test]
    fn latest_confidence_tracks_the_current_completion_cycle() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "Scored work".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let mut minute = 0;
        let mut at = || {
            minute += 1;
            ts(&format!("2026-08-19T01:{minute:02}:00Z"))
        };
        let set_status = |at: Timestamp, status: Status| {
            update(
                &store,
                &id,
                at,
                TicketPatch {
                    status: Some(status),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let note = |at: Timestamp, confidence: Option<u64>| {
            add_note_with_metadata(
                &store,
                &id,
                Ulid::new(),
                at,
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: false,
                    human_edited: false,
                    summary: None,
                    confidence: confidence.map(|value| Confidence::new(value).unwrap()),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "note".into(),
            )
            .unwrap()
        };
        let score = |ticket: &Ticket| latest_confidence(ticket).map(Confidence::get);

        // No score anywhere, and an active ticket never reports one.
        let t = set_status(at(), Status::Started);
        assert_eq!(score(&t), None);
        let t = note(at(), Some(40));
        assert_eq!(
            score(&t),
            None,
            "started tickets have no current confidence"
        );
        // A score written during this cycle, before the completion flip, counts: some
        // surfaces append the completing note before changing the status.
        let t = set_status(at(), Status::Completed);
        assert_eq!(score(&t), Some(40));
        // Newer scores win; unscored notes do not clear the score.
        let t = note(at(), Some(82));
        assert_eq!(score(&t), Some(82));
        let t = note(at(), None);
        assert_eq!(score(&t), Some(82));
        // A zero score is a real score, not "absent".
        let t = note(at(), Some(0));
        assert_eq!(score(&t), Some(0));
        let t = note(at(), Some(82));
        let t2 = set_status(at(), Status::Verified);
        assert_eq!(score(&t), Some(82));
        assert_eq!(
            score(&t2),
            Some(82),
            "verification keeps the completion score"
        );
        // Leaving for a non-active status hides it; returning without a reopen restores it.
        let t = set_status(at(), Status::Backlog);
        assert_eq!(score(&t), None);
        let t = set_status(at(), Status::Completed);
        assert_eq!(score(&t), Some(82), "backlog is not a reopen");
        // Reopen: the old score never survives into the next completion.
        let t = set_status(at(), Status::Started);
        assert_eq!(score(&t), None);
        let t = set_status(at(), Status::Completed);
        assert_eq!(score(&t), None, "re-completed without a new score");
        let t = note(at(), Some(91));
        assert_eq!(score(&t), Some(91));
        // Re-enqueue straight to Not Started is a reopen too.
        set_status(at(), Status::NotStarted);
        let t = set_status(at(), Status::Completed);
        assert_eq!(score(&t), None);
        let mut t = note(at(), Some(77));
        assert_eq!(score(&t), Some(77));
        // A Not Working report reopens without a "Status changed" note.
        prepare_not_working(
            &mut t,
            at(),
            Some((Ulid::new(), "broken".into())),
            false,
            None,
        )
        .unwrap();
        assert_eq!(t.status, Status::NotStarted);
        t.status = Status::Completed;
        assert_eq!(score(&t), None, "a Not Working report bounds the cycle");
    }

    #[test]
    fn latest_confidence_handles_legacy_and_equal_timestamps() {
        let note = |id: &str, kind: NoteKind, at: &str, confidence: Option<u64>, text: &str| Note {
            id: Ulid::from_string(id).unwrap(),
            kind,
            created_at: ts(at),
            edited_at: ts(at),
            summary: None,
            confidence: confidence.map(|value| Confidence::new(value).unwrap()),
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: text.into(),
        };
        let mut ticket = Ticket {
            status: Status::Completed,
            ..Default::default()
        };
        // Legacy file: no transition notes at all, so every scored note is in-cycle.
        ticket.notes = vec![
            note(
                "01ARZ3NDEKTSV4RRFFQ69G5FB1",
                NoteKind::Regular,
                "2026-08-19T01:00:00Z",
                Some(55),
                "a",
            ),
            note(
                "01ARZ3NDEKTSV4RRFFQ69G5FB2",
                NoteKind::Regular,
                "2026-08-19T01:00:00Z",
                Some(66),
                "b",
            ),
        ];
        assert_eq!(
            latest_confidence(&ticket).map(Confidence::get),
            Some(66),
            "id breaks ties"
        );
        // A reopen sharing the scored note's timestamp but a later id bounds it out.
        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FB3",
            NoteKind::Activity,
            "2026-08-19T01:00:00Z",
            None,
            "Status changed from Completed to Started",
        ));
        assert_eq!(latest_confidence(&ticket), None);
        // Only automatic activity notes reopen; a regular note quoting the text does not.
        ticket.notes.pop();
        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FB3",
            NoteKind::Regular,
            "2026-08-19T02:00:00Z",
            None,
            "Status changed from Completed to Started",
        ));
        assert_eq!(latest_confidence(&ticket).map(Confidence::get), Some(66));
        ticket.status = Status::Archive;
        assert_eq!(latest_confidence(&ticket), None);
    }

    #[test]
    fn reopening_verified_ticket_resets_and_restamps_lifecycle_timestamps() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "Repeat work cycle".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let completed_at = ts("2026-08-19T01:00:00Z");
        update(
            &store,
            &id,
            completed_at.clone(),
            TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        let verified_at = ts("2026-08-19T02:00:00Z");
        update(
            &store,
            &id,
            verified_at.clone(),
            TicketPatch {
                status: Some(Status::Verified),
                ..Default::default()
            },
        )
        .unwrap();

        let reopened = update(
            &store,
            &id,
            ts("2026-08-19T03:00:00Z"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reopened.status, Status::Started);
        assert_eq!(reopened.completed_at, None);
        assert_eq!(reopened.verified_at, None);

        let recompleted_at = ts("2026-08-19T04:00:00Z");
        let recompleted = update(
            &store,
            &id,
            recompleted_at.clone(),
            TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(recompleted.completed_at, Some(recompleted_at));
        assert_eq!(recompleted.verified_at, None);
        assert_ne!(recompleted.completed_at, Some(completed_at));
        assert_ne!(recompleted.verified_at, Some(verified_at));
    }

    #[test]
    fn reopening_completed_ticket_clears_lifecycle_timestamps_for_each_active_status() {
        for (id, active_status) in [
            ("01ARZ3NDEKTSV4RRFFQ69G5FB0", Status::Started),
            ("01ARZ3NDEKTSV4RRFFQ69G5FB1", Status::NotStarted),
        ] {
            let (_d, store) = store();
            let id = Ulid::from_string(id).unwrap();
            create(
                &store,
                id,
                "HS",
                ts("2026-08-19T00:00:00Z"),
                NewTicket {
                    title: "Reopen completed ticket".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            update(
                &store,
                &id,
                ts("2026-08-19T01:00:00Z"),
                TicketPatch {
                    status: Some(Status::Completed),
                    ..Default::default()
                },
            )
            .unwrap();

            let reopened = update(
                &store,
                &id,
                ts("2026-08-19T02:00:00Z"),
                TicketPatch {
                    status: Some(active_status),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(reopened.status, active_status);
            assert_eq!(reopened.completed_at, None);
            assert_eq!(reopened.verified_at, None);
        }
    }

    #[test]
    fn explicit_active_status_repairs_legacy_terminal_timestamps() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        let mut legacy = create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "Legacy reopened ticket".into(),
                ..Default::default()
            },
        )
        .unwrap();
        legacy.status = Status::Started;
        legacy.completed_at = Some(ts("2026-08-19T01:00:00Z"));
        legacy.verified_at = Some(ts("2026-08-19T02:00:00Z"));
        store.write_ticket(&legacy).unwrap();

        let repaired = update(
            &store,
            &id,
            ts("2026-08-19T03:00:00Z"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(repaired.completed_at, None);
        assert_eq!(repaired.verified_at, None);
    }

    #[test]
    fn create_persists_initial_backlog_status_and_normalizes_up_next() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let created = create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "Deferred work".into(),
                category: "task".into(),
                status: Status::Backlog,
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(created.status, Status::Backlog);
        assert!(!created.up_next);
        let persisted = store.read_ticket(&id).unwrap();
        assert_eq!(persisted.status, Status::Backlog);
        assert!(!persisted.up_next);
    }

    #[test]
    fn status_changes_append_durable_activity_timeline_entries() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();

        let started = update(
            &store,
            &id,
            ts("2026-08-19T00:01:00Z"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(started.notes.len(), 2);
        assert_eq!(started.notes[0].kind, NoteKind::Activity);
        assert_eq!(
            started.notes[0].text,
            "Status changed from Not Started to Started"
        );
        assert_eq!(
            started.notes[1].text,
            "Started phase changed from Unspecified to Analyzing"
        );

        let unchanged = update(
            &store,
            &id,
            ts("2026-08-19T00:02:00Z"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            unchanged.notes.len(),
            2,
            "same-state patches are not events"
        );

        let closed = close(
            &store,
            &id,
            ts("2026-08-19T00:03:00Z"),
            CloseReason::Completed,
            None,
        )
        .unwrap();
        assert_eq!(closed.notes.len(), 3);
        assert_eq!(
            closed.notes[2].text,
            "Status changed from Started to Completed"
        );
    }

    #[test]
    fn started_phase_changes_record_each_real_transition_once() {
        let (_d, store) = store();
        let id = Ulid::new();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let update_phase = |time, phase| {
            update(
                &store,
                &id,
                ts(time),
                TicketPatch {
                    started_phase: Some(phase),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        // A phase alone on unstarted work now starts it (HS2-QZVKDV); that path and the
        // closed-work refusal are pinned in `claim_status_tests`.
        let started = update(
            &store,
            &id,
            ts("2026-08-19T00:02:00Z"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(started.notes.len(), 2);
        let planning = update_phase("2026-08-19T00:03:00Z", Some(StartedPhase::Planning));
        assert_eq!(
            planning.notes.last().unwrap().text,
            "Started phase changed from Analyzing to Planning"
        );
        assert_eq!(
            update_phase("2026-08-19T00:04:00Z", Some(StartedPhase::Planning))
                .notes
                .len(),
            3
        );
        let cleared = update_phase("2026-08-19T00:05:00Z", None);
        assert_eq!(
            cleared.notes.last().unwrap().text,
            "Started phase changed from Planning to Unspecified"
        );
        let working = update_phase("2026-08-19T00:06:00Z", Some(StartedPhase::Working));
        assert_eq!(
            working.notes.last().unwrap().text,
            "Started phase changed from Unspecified to Working"
        );
        let completed = update(
            &store,
            &id,
            ts("2026-08-19T00:07:00Z"),
            TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            completed.notes.last().unwrap().text,
            "Status changed from Started to Completed"
        );
        assert_eq!(completed.started_phase, None);
    }

    /// HS2-0DH8ZS: an empty patch (a note-only API update) neither rewrites the ticket
    /// file nor bumps `updated_at`, so it costs no write and no git commit.
    #[test]
    fn empty_update_patch_does_not_rewrite_the_ticket() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let path = store.ticket_path(&id);
        std::fs::write(&path, std::fs::read_to_string(&path).unwrap() + "\n").unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let t = update(
            &store,
            &id,
            ts("2026-08-19T01:00:00Z"),
            TicketPatch::default(),
        )
        .unwrap();
        assert_eq!(t.updated_at.as_str(), "2026-08-19T00:00:00Z");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        // A real change still writes.
        let t = update(
            &store,
            &id,
            ts("2026-08-19T02:00:00Z"),
            TicketPatch {
                title: Some("renamed".into()),
                ..TicketPatch::default()
            },
        )
        .unwrap();
        assert_eq!(t.updated_at.as_str(), "2026-08-19T02:00:00Z");
        assert_ne!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn add_note_appends_and_bumps_updated_at() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();

        let n1 = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        let t = add_note(
            &store,
            &id,
            n1,
            ts("2026-08-19T01:00:00Z"),
            NoteKind::Regular,
            "did the thing".into(),
        )
        .unwrap();
        assert_eq!(t.notes.len(), 1);
        assert_eq!(t.notes[0].text, "did the thing");
        assert_eq!(t.updated_at.as_str(), "2026-08-19T01:00:00Z");

        // A second note appends (order preserved), persisted to disk.
        let n2 = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap();
        add_note(
            &store,
            &id,
            n2,
            ts("t2"),
            NoteKind::Regular,
            "and again".into(),
        )
        .unwrap();
        let reread = store.read_ticket(&id).unwrap();
        assert_eq!(reread.notes.len(), 2);
        assert_eq!(reread.notes[1].text, "and again");

        let original_created = reread.notes[0].created_at.clone();
        let edited = edit_note(
            &store,
            &id,
            &n1,
            ts("2026-08-19T03:00:00Z"),
            "did the corrected thing".into(),
        )
        .unwrap();
        assert_eq!(edited.notes[0].text, "did the corrected thing");
        assert_eq!(edited.notes[0].created_at, original_created);
        assert_eq!(edited.notes[0].edited_at.as_str(), "2026-08-19T03:00:00Z");

        let deleted = delete_note(&store, &id, &n1, ts("2026-08-19T04:00:00Z")).unwrap();
        assert_eq!(deleted.notes.len(), 1);
        assert_eq!(deleted.notes[0].id, n2);
        assert_eq!(deleted.updated_at.as_str(), "2026-08-19T04:00:00Z");
        assert!(delete_note(&store, &id, &n1, ts("t5")).is_err());
    }

    #[test]
    fn deleting_source_note_cascades_only_its_ai_feedback() {
        let (_dir, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let source = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        let other = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap();
        add_note(
            &store,
            &id,
            source,
            ts("t1"),
            NoteKind::Regular,
            "source".into(),
        )
        .unwrap();
        add_note(
            &store,
            &id,
            other,
            ts("t2"),
            NoteKind::Regular,
            "other".into(),
        )
        .unwrap();
        for (suffix, target, rating) in [
            ("2", source, "Helpful — keep suggestions like this."),
            ("3", source, "Not helpful — stop suggestions like this."),
            ("4", other, "Helpful — keep suggestions like this."),
        ] {
            let feedback =
                Ulid::from_string(&format!("01ARZ3NDEKTSV4RRFFQ69G5FB{suffix}")).unwrap();
            add_note(
                &store,
                &id,
                feedback,
                ts("t3"),
                NoteKind::Regular,
                format!("AI feedback for note:{target}: {rating}\n\nDetail"),
            )
            .unwrap();
        }
        let first_feedback = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB2").unwrap();
        assert!(
            std::fs::read_to_string(store.ticket_path(&id))
                .unwrap()
                .contains(&format!("feedback_for: {source}"))
        );
        let edited = edit_note(
            &store,
            &id,
            &first_feedback,
            ts("t3b"),
            "Edited rating".into(),
        )
        .unwrap();
        assert_eq!(
            edited
                .notes
                .iter()
                .find(|note| note.id == first_feedback)
                .unwrap()
                .feedback_for,
            Some(source)
        );
        let remaining = delete_note(&store, &id, &source, ts("t4")).unwrap();
        assert_eq!(remaining.notes.len(), 2);
        assert_eq!(remaining.notes[0].id, other);
        assert_eq!(remaining.notes[1].ai_feedback_for_note(), Some(other));
        assert_eq!(store.read_ticket(&id).unwrap().notes, remaining.notes);
    }

    #[test]
    fn ai_feedback_revision_withdrawal_and_refill_keep_one_source_note() {
        use hotsheet_model::{AiFeedbackRating, AttachmentActorRole, NoteActor};
        let (_dir, store) = store();
        let id = Ulid::new();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let actor = Some(NoteActor {
            role: AttachmentActorRole::Human,
            id: Some("rater-1".into()),
            on_behalf_of: None,
        });
        let rate = |at, value, detail| {
            rate_ai_content(
                &store,
                &id,
                ts(at),
                "activity:run-1",
                value,
                detail,
                actor.clone(),
            )
            .unwrap()
        };
        let first = rate(
            "2026-08-19T00:01:00Z",
            Some(AiFeedbackRating::Helpful),
            Some("clear".into()),
        );
        let rating_id = first.notes[0].id;
        assert_eq!(first.notes[0].created_at.as_str(), "2026-08-19T00:01:00Z");
        let corrected = rate(
            "2026-08-19T00:02:00Z",
            Some(AiFeedbackRating::NotHelpful),
            Some("too broad".into()),
        );
        assert_eq!(corrected.notes.len(), 1);
        assert_eq!(corrected.notes[0].id, rating_id);
        assert_eq!(
            corrected.notes[0].ai_feedback_value().unwrap().rating,
            Some(AiFeedbackRating::NotHelpful)
        );
        let withdrawn = rate("2026-08-19T00:03:00Z", None, None);
        assert_eq!(withdrawn.notes[0].ai_feedback_value().unwrap().rating, None);
        assert!(withdrawn.notes[0].text.contains("Withdrawn"));
        let restored = rate(
            "2026-08-19T00:04:00Z",
            Some(AiFeedbackRating::Helpful),
            None,
        );
        assert_eq!(restored.notes.len(), 1);
        assert_eq!(restored.notes[0].id, rating_id);
        let persisted = store.read_ticket(&id).unwrap();
        assert_eq!(
            persisted.notes[0].ai_feedback_value().unwrap().rating,
            Some(AiFeedbackRating::Helpful)
        );
        let second_actor = Some(NoteActor {
            role: AttachmentActorRole::Human,
            id: Some("rater-2".into()),
            on_behalf_of: None,
        });
        let two = rate_ai_content(
            &store,
            &id,
            ts("2026-08-19T00:05:00Z"),
            "activity:run-1",
            Some(AiFeedbackRating::Helpful),
            None,
            second_actor,
        )
        .unwrap();
        assert_eq!(two.notes.len(), 2);
        assert!(
            rate_ai_content(
                &store,
                &id,
                ts("2026-08-19T00:06:00Z"),
                "",
                Some(AiFeedbackRating::Helpful),
                None,
                actor
            )
            .is_err()
        );
    }

    #[test]
    fn hs2_hb31z3_note_ratings_name_a_live_note_on_the_same_ticket() {
        let (_dir, store) = store();
        let (id, other) = (Ulid::new(), Ulid::new());
        for ticket in [id, other] {
            create(&store, ticket, "HS", ts("t0"), NewTicket::default()).unwrap();
        }
        let (note, foreign) = (Ulid::new(), Ulid::new());
        add_note(
            &store,
            &id,
            note,
            ts("t1"),
            NoteKind::Regular,
            "answer".into(),
        )
        .unwrap();
        add_note(
            &store,
            &other,
            foreign,
            ts("t1"),
            NoteKind::Regular,
            "elsewhere".into(),
        )
        .unwrap();
        let actor = Some(hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Human,
            id: Some("rater-1".into()),
            on_behalf_of: None,
        });
        let rate = |target: String, rating| {
            rate_ai_content(&store, &id, ts("t2"), &target, rating, None, actor.clone())
        };
        let refused = |target: String| {
            let error = rate(target, Some(hotsheet_model::AiFeedbackRating::Helpful)).unwrap_err();
            assert!(error.to_string().contains("note on this ticket"), "{error}");
        };

        refused(format!("note:{}", Ulid::new()));
        refused(format!("note:{foreign}"));
        refused("note:not-a-ulid".into());
        assert_eq!(
            store.read_ticket(&id).unwrap().notes.len(),
            1,
            "refusals never write"
        );

        let rated = rate(
            format!("note:{}", note.to_string().to_lowercase()),
            Some(hotsheet_model::AiFeedbackRating::Helpful),
        )
        .unwrap();
        assert_eq!(rated.notes.len(), 2);
        rate(
            format!("note:{note}"),
            Some(hotsheet_model::AiFeedbackRating::NotHelpful),
        )
        .unwrap();
        assert!(
            rate(
                "activity:outside-the-ticket".into(),
                Some(hotsheet_model::AiFeedbackRating::Helpful)
            )
            .is_ok()
        );

        // Deleting the rated note removes its ratings, and it can no longer be rated.
        let deleted = delete_note(&store, &id, &note, ts("t3")).unwrap();
        assert!(
            deleted
                .notes
                .iter()
                .all(|item| item.ai_feedback_for_note() != Some(note))
        );
        refused(format!("note:{note}"));
        assert!(
            rate(format!("note:{note}"), None).is_err(),
            "nothing left to withdraw"
        );
    }

    #[test]
    fn human_text_edits_of_ai_notes_are_durable_and_sticky() {
        let (_dir, store) = store();
        let id = Ulid::new();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        let note_id = Ulid::new();
        let ai = hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("codex-session".into()),
            on_behalf_of: None,
        };
        let human = hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Human,
            id: Some("reviewer".into()),
            on_behalf_of: None,
        };
        add_note_with_metadata(
            &store,
            &id,
            note_id,
            ts("t1"),
            NoteKind::Regular,
            NoteMetadataInput {
                actor: Some(ai.clone()),
                ..Default::default()
            },
            "original".into(),
        )
        .unwrap();
        let edit = |text: Option<&str>, actor: Option<hotsheet_model::NoteActor>| {
            edit_note_with_metadata(
                &store,
                &id,
                &note_id,
                ts("t2"),
                NoteEditInput {
                    kind: None,
                    text: text.map(str::to_owned),
                    summary: None,
                    confidence: None,
                    actor,
                    allow_feedback_prompt_edit: false,
                    response_to: None,
                },
            )
            .unwrap()
            .notes
            .into_iter()
            .find(|note| note.id == note_id)
            .unwrap()
        };
        assert!(!edit(Some("original"), Some(human.clone())).human_edited);
        assert!(!edit(Some("agent revision"), Some(ai.clone())).human_edited);
        assert!(!edit(None, Some(human.clone())).human_edited);
        assert!(edit(Some("human revision"), Some(human.clone())).human_edited);
        let reverted = edit(Some("original"), Some(human));
        assert!(reverted.human_edited);
        assert_eq!(reverted.actor, Some(ai));
        assert!(store.read_ticket(&id).unwrap().notes[0].human_edited);
    }

    #[test]
    fn hs2_5e8y9r_human_kind_repair_preserves_ai_actor_and_marks_review() {
        let (_dir, store) = store();
        let id = Ulid::new();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        let note_id = Ulid::new();
        let ai = hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("synthetic-session".into()),
            on_behalf_of: None,
        };
        add_note_with_metadata(
            &store,
            &id,
            note_id,
            ts("t1"),
            NoteKind::Regular,
            NoteMetadataInput {
                actor: Some(ai.clone()),
                ..Default::default()
            },
            "FEEDBACK NEEDED: choose an option".into(),
        )
        .unwrap();
        let unchanged = edit_note_with_metadata(
            &store,
            &id,
            &note_id,
            ts("t2"),
            NoteEditInput {
                kind: None,
                text: None,
                summary: None,
                confidence: Some(None),
                actor: Some(hotsheet_model::NoteActor {
                    role: hotsheet_model::AttachmentActorRole::Human,
                    id: None,
                    on_behalf_of: None,
                }),
                allow_feedback_prompt_edit: false,
                response_to: None,
            },
        )
        .unwrap();
        assert!(
            !unchanged
                .notes
                .iter()
                .find(|note| note.id == note_id)
                .unwrap()
                .human_edited
        );
        let repaired = edit_note_with_metadata(
            &store,
            &id,
            &note_id,
            ts("t2"),
            NoteEditInput {
                kind: Some(NoteKind::FeedbackNeeded),
                text: None,
                summary: None,
                confidence: None,
                actor: Some(hotsheet_model::NoteActor {
                    role: hotsheet_model::AttachmentActorRole::Human,
                    id: None,
                    on_behalf_of: None,
                }),
                allow_feedback_prompt_edit: false,
                response_to: None,
            },
        )
        .unwrap();
        let note = repaired
            .notes
            .iter()
            .find(|note| note.id == note_id)
            .unwrap();
        assert_eq!(note.actor, Some(ai));
        assert!(note.human_edited);
        assert!(note.feedback_request);
        assert_eq!(note.kind, NoteKind::FeedbackNeeded);
    }

    #[test]
    fn hs2_q0gwxt_summary_set_and_clear_preserve_ai_authorship() {
        let (_dir, store) = store();
        let id = Ulid::new();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        let note_id = Ulid::new();
        let ai = hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("synthetic-session".into()),
            on_behalf_of: None,
        };
        add_note_with_metadata(
            &store,
            &id,
            note_id,
            ts("t1"),
            NoteKind::Activity,
            NoteMetadataInput {
                actor: Some(ai.clone()),
                ..Default::default()
            },
            "Completed synthetic work".into(),
        )
        .unwrap();
        for (value, expected) in [
            (
                Some("Revised headline".to_owned()),
                Some("Revised headline"),
            ),
            (None, None),
        ] {
            let ticket = edit_note_with_metadata(
                &store,
                &id,
                &note_id,
                ts("t2"),
                NoteEditInput {
                    summary: Some(value),
                    actor: Some(hotsheet_model::NoteActor {
                        role: hotsheet_model::AttachmentActorRole::Human,
                        id: None,
                        on_behalf_of: None,
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
            let note = ticket.notes.iter().find(|note| note.id == note_id).unwrap();
            assert_eq!(note.summary.as_deref(), expected);
            assert_eq!(note.actor, Some(ai.clone()));
            assert!(note.human_edited);
            assert_eq!(note.text, "Completed synthetic work");
        }
    }

    #[test]
    fn hs2_5e8y9r_human_confidence_repair_marks_ai_note_only_when_changed() {
        let (_dir, store) = store();
        let id = Ulid::new();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        let note_id = Ulid::new();
        let ai = hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("synthetic-session".into()),
            on_behalf_of: None,
        };
        add_note_with_metadata(
            &store,
            &id,
            note_id,
            ts("t1"),
            NoteKind::Regular,
            NoteMetadataInput {
                actor: Some(ai.clone()),
                confidence: Some(Confidence::new(70).unwrap()),
                ..Default::default()
            },
            "Synthetic completion".into(),
        )
        .unwrap();
        let edit = |confidence| {
            edit_note_with_metadata(
                &store,
                &id,
                &note_id,
                ts("t2"),
                NoteEditInput {
                    kind: None,
                    text: None,
                    summary: None,
                    confidence: Some(confidence),
                    actor: Some(hotsheet_model::NoteActor {
                        role: hotsheet_model::AttachmentActorRole::Human,
                        id: None,
                        on_behalf_of: None,
                    }),
                    allow_feedback_prompt_edit: false,
                    response_to: None,
                },
            )
            .unwrap()
            .notes
            .into_iter()
            .find(|note| note.id == note_id)
            .unwrap()
        };
        assert!(!edit(Some(Confidence::new(70).unwrap())).human_edited);
        let changed = edit(Some(Confidence::new(80).unwrap()));
        assert!(changed.human_edited);
        assert_eq!(changed.confidence, Some(Confidence::new(80).unwrap()));
        assert_eq!(changed.actor, Some(ai));
    }

    #[test]
    fn legacy_distillation_keeps_ai_provenance_after_human_rewrites_marker() {
        let (_dir, store) = store();
        let id = Ulid::new();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        let note_id = Ulid::new();
        add_note(
            &store,
            &id,
            note_id,
            ts("t1"),
            NoteKind::Activity,
            "<!-- hotsheet:activity-distillation:v1:legacy -->\nAI summary".into(),
        )
        .unwrap();
        let changed = edit_note_with_metadata(
            &store,
            &id,
            &note_id,
            ts("t2"),
            NoteEditInput {
                kind: None,
                text: Some("Human summary".into()),
                summary: None,
                confidence: None,
                actor: Some(hotsheet_model::NoteActor {
                    role: hotsheet_model::AttachmentActorRole::Human,
                    id: None,
                    on_behalf_of: None,
                }),
                allow_feedback_prompt_edit: false,
                response_to: None,
            },
        )
        .unwrap();
        let note = changed
            .notes
            .iter()
            .find(|note| note.id == note_id)
            .unwrap();
        assert!(note.human_edited);
        assert_eq!(
            note.actor.as_ref().unwrap().role,
            hotsheet_model::AttachmentActorRole::Ai
        );
        assert_eq!(note.actor.as_ref().unwrap().id.as_deref(), Some("hotsheet"));
    }

    /// HS2-2MJCMV: cross-ticket selectors resolve through an injected resolver (the
    /// server's index), and the store-walking wrapper keeps the walk's answer.
    #[test]
    fn attachment_reference_selectors_resolve_through_the_injected_resolver() {
        let (_d, store) = store();
        let owner = create(
            &store,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap(),
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let target_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        create(
            &store,
            target_id,
            "HS",
            ts("2026-08-19T00:00:01Z"),
            NewTicket::default(),
        )
        .unwrap();
        let (target, _) = store
            .write_attachment(
                &target_id,
                Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap(),
                ts("2026-08-19T00:01:00Z"),
                "proof.png",
                b"bytes",
            )
            .unwrap();
        let note = format!("see attachment:[{}]proof.png", target.slug);
        assert!(attachment_reference_warnings(&store, &owner, &note).is_empty());

        // A corrupt decoy declaring the slug fails the walk, so the walking wrapper warns
        // while an index-backed resolver still finds the real ticket.
        let decoy = store.ticket_path(&Ulid::new());
        std::fs::create_dir_all(decoy.parent().unwrap()).unwrap();
        std::fs::write(&decoy, format!("---\nslug: {}\n---\nbroken", target.slug)).unwrap();
        assert_eq!(
            attachment_reference_warnings(&store, &owner, &note).len(),
            1
        );
        let calls = std::cell::Cell::new(0);
        let indexed = |needle: &str| {
            calls.set(calls.get() + 1);
            assert!(needle.eq_ignore_ascii_case(&target.slug));
            Ok(Some(target.clone()))
        };
        assert!(attachment_reference_warnings_with(&owner, &note, indexed).is_empty());
        assert_eq!(calls.get(), 1);
        // An injected miss is reported as a missing ticket.
        let warnings = attachment_reference_warnings_with(&owner, &note, |_| Ok(None));
        assert!(warnings[0].contains("missing ticket"), "{warnings:?}");
    }

    #[test]
    fn attachment_reference_warnings_use_the_longest_real_name_and_allow_later_uploads() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let other_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let other = create(
            &store,
            other_id,
            "HS",
            ts("2026-08-19T00:00:01Z"),
            NewTicket::default(),
        )
        .unwrap();
        store
            .write_attachment(
                &id,
                Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap(),
                ts("2026-08-19T00:01:00Z"),
                "proof.png",
                b"short",
            )
            .unwrap();
        let (owner, _) = store
            .write_attachment(
                &id,
                Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB2").unwrap(),
                ts("2026-08-19T00:01:01Z"),
                "proof.png.extra",
                b"long",
            )
            .unwrap();
        store
            .write_attachment(
                &other.id,
                Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB3").unwrap(),
                ts("2026-08-19T00:01:02Z"),
                "cross ticket.svg",
                b"cross",
            )
            .unwrap();

        assert!(
            attachment_reference_warnings(
                &store,
                &owner,
                &format!(
                    "Local attachment:proof.png.extra. and `attachment:[{}]cross ticket.svg`.",
                    other.slug
                ),
            )
            .is_empty()
        );

        let warnings = attachment_reference_warnings(
            &store,
            &owner,
            "Missing attachment:later.png and attachment:[HS-NOTREAL]proof.png.",
        );
        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].contains("attachment:later.png"));
        assert!(warnings[1].contains("missing ticket 'HS-NOTREAL'"));
        assert!(
            attachment_reference_warnings(
                &store,
                &owner,
                "Resolve the longest filename after attachment: liberally.",
            )
            .is_empty()
        );

        // The note is accepted before its payload exists; after upload the same text resolves.
        let note = "Upload follows: attachment:later.png.";
        assert_eq!(attachment_reference_warnings(&store, &owner, note).len(), 1);
        let backtick_note = "Upload follows: ``attachment:later`proof.png``.";
        let backtick_warnings = attachment_reference_warnings(&store, &owner, backtick_note);
        assert_eq!(backtick_warnings.len(), 1);
        assert!(backtick_warnings[0].contains("attachment:later`proof.png"));
        let (owner, _) = store
            .write_attachment(
                &id,
                Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB4").unwrap(),
                ts("2026-08-19T00:01:03Z"),
                "later.png",
                b"later",
            )
            .unwrap();
        assert!(attachment_reference_warnings(&store, &owner, note).is_empty());
        let (owner, _) = store
            .write_attachment(
                &id,
                Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB9").unwrap(),
                ts("2026-08-19T00:01:04Z"),
                "later`proof.png",
                b"later quoted",
            )
            .unwrap();
        assert!(attachment_reference_warnings(&store, &owner, backtick_note).is_empty());
    }

    #[test]
    fn note_writes_canonicalize_unambiguous_attachment_ids_but_preserve_identity_examples() {
        let (_d, store) = store();
        let owner_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let other_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        let duplicate_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB5").unwrap();
        create(
            &store,
            owner_id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let other = create(
            &store,
            other_id,
            "HS",
            ts("2026-08-19T00:00:01Z"),
            NewTicket::default(),
        )
        .unwrap();
        let third = create(
            &store,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB6").unwrap(),
            "HS",
            ts("2026-08-19T00:00:02Z"),
            NewTicket::default(),
        )
        .unwrap();
        let owner_attachment = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap();
        let other_attachment = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB2").unwrap();
        let unrepresentable_attachment = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB8").unwrap();
        store
            .write_attachment(
                &owner_id,
                owner_attachment,
                ts("2026-08-19T00:01:00Z"),
                "proof.png",
                b"owner",
            )
            .unwrap();
        store
            .write_attachment(
                &owner_id,
                unrepresentable_attachment,
                ts("2026-08-19T00:01:01Z"),
                "proof`quote.png",
                b"unrepresentable",
            )
            .unwrap();
        store
            .write_attachment(
                &other.id,
                other_attachment,
                ts("2026-08-19T00:01:01Z"),
                "cross ticket.svg",
                b"other",
            )
            .unwrap();
        for ticket in [&other, &third] {
            store
                .write_attachment(
                    &ticket.id,
                    duplicate_id,
                    ts("2026-08-19T00:01:02Z"),
                    "ambiguous.png",
                    b"duplicate",
                )
                .unwrap();
        }

        let note_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB7").unwrap();
        let added = add_note(
            &store,
            &owner_id,
            note_id,
            ts("2026-08-19T00:02:00Z"),
            NoteKind::Regular,
            format!(
                "Evidence: {owner_attachment}; cross: {other_attachment}; ambiguous: {duplicate_id}; unrepresentable: {unrepresentable_attachment}.\n\
                 Identity examples: `{owner_attachment}`, ``{other_attachment}``, and /attachments/{owner_attachment}.\n\
                 Authored repetition: attachment:proof.png (attachment:proof.png).\n\
                 ```text\n{other_attachment}\n```"
            ),
        )
        .unwrap();
        let text = &added.notes[0].text;
        assert!(text.contains("Evidence: attachment:proof.png"));
        assert!(text.contains(&format!(
            "cross: `attachment:[{}]cross ticket.svg`",
            other.slug
        )));
        assert!(text.contains(&format!("ambiguous: {duplicate_id}")));
        assert!(text.contains("unrepresentable: ``attachment:proof`quote.png``"));
        assert_eq!(
            attachment_reference(None, "proof`quote.png"),
            "``attachment:proof`quote.png``"
        );
        assert_eq!(
            attachment_reference(None, "proof`.png`"),
            "`` attachment:proof`.png` ``"
        );
        assert!(text.contains(&format!("`{owner_attachment}`")));
        assert!(text.contains(&format!("``{other_attachment}``")));
        assert!(text.contains(&format!("/attachments/{owner_attachment}")));
        assert!(text.contains("attachment:proof.png (attachment:proof.png)"));
        assert!(text.contains(&format!("```text\n{other_attachment}\n```")));

        let edited = edit_note(
            &store,
            &owner_id,
            &note_id,
            ts("2026-08-19T00:03:00Z"),
            format!("Visual evidence: attachment:proof.png ({owner_attachment})."),
        )
        .unwrap();
        assert_eq!(
            edited.notes[0].text,
            "Visual evidence: attachment:proof.png."
        );
    }

    #[test]
    fn hs2_cv5nmc_concurrent_kind_and_score_edits_preserve_source_metadata() {
        let (_dir, store) = store();
        let ticket = titled(&store, "Synthetic concurrent note correction");
        let id = ticket.id;
        let request_id = Ulid::new();
        let source_id = Ulid::new();
        let created = ts("2026-10-26T01:00:00Z");
        add_note(
            &store,
            &id,
            request_id,
            created.clone(),
            NoteKind::FeedbackNeeded,
            "Synthetic choice?".into(),
        )
        .unwrap();
        let original = add_note_with_metadata(
            &store,
            &id,
            source_id,
            created.clone(),
            NoteKind::Regular,
            NoteMetadataInput {
                kind_explicit: true,
                summary: Some("Synthetic answer".into()),
                confidence: Some(Confidence::new(82).unwrap()),
                response_to: Some(request_id.to_string()),
                human_edited: true,
                actor: Some(hotsheet_model::NoteActor {
                    role: hotsheet_model::AttachmentActorRole::Ai,
                    id: Some("synthetic-worker".into()),
                    on_behalf_of: None,
                }),
                ..Default::default()
            },
            "Synthetic reply with evidence reference.".into(),
        )
        .unwrap();
        let source = original
            .notes
            .iter()
            .find(|n| n.id == source_id)
            .unwrap()
            .clone();
        let barrier = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            for edit in [
                NoteEditInput {
                    kind: Some(NoteKind::Status),
                    ..Default::default()
                },
                NoteEditInput {
                    confidence: Some(Some(Confidence::new(90).unwrap())),
                    ..Default::default()
                },
            ] {
                let barrier = &barrier;
                let store = &store;
                scope.spawn(move || {
                    barrier.wait();
                    edit_note_with_metadata(
                        store,
                        &id,
                        &source_id,
                        ts("2026-10-26T02:00:00Z"),
                        edit,
                    )
                    .unwrap();
                });
            }
            barrier.wait();
        });
        let result = store.read_ticket(&id).unwrap();
        let note = result.notes.iter().find(|n| n.id == source_id).unwrap();
        let mut expected = source;
        expected.kind = NoteKind::Status;
        expected.confidence = Some(Confidence::new(90).unwrap());
        expected.edited_at = ts("2026-10-26T02:00:00Z");
        assert_eq!(note, &expected);
        assert_eq!(result.attachments, original.attachments);
        assert_eq!(
            result
                .notes
                .iter()
                .filter(|n| n.kind == NoteKind::Activity)
                .count(),
            1
        );
        let before = std::fs::read(store.ticket_path(&id)).unwrap();
        assert!(matches!(
            edit_note_with_metadata(
                &store,
                &id,
                &source_id,
                ts("2026-10-26T03:00:00Z"),
                NoteEditInput {
                    kind: Some(NoteKind::FeedbackDraft),
                    ..Default::default()
                }
            ),
            Err(StoreError::InvalidNoteKindEdit)
        ));
        assert_eq!(std::fs::read(store.ticket_path(&id)).unwrap(), before);
    }

    /// HS2-4ZC8VT: an AI note that asks a CHOICE or labels FEEDBACK NEEDED in a heading is
    /// written as regular, unchanged, and warns until its kind is corrected; a human note
    /// with the same text never warns; an AI request that cites a note id warns.
    #[test]
    fn hs2_4zc8vt_ai_question_stored_as_regular_warns_without_inference() {
        let (_dir, store) = store();
        let id = titled(&store, "Synthetic unflagged prompt").id;
        let actor = |role| {
            Some(hotsheet_model::NoteActor {
                role,
                id: Some("synthetic".into()),
                on_behalf_of: None,
            })
        };
        let heading = "## Plan \u{2014} FEEDBACK NEEDED before building\n\nCHOICE: Which layout?\n- Wide\n- Narrow";
        let mut written = None;
        for (explicit, role, warns) in [
            (false, hotsheet_model::AttachmentActorRole::Ai, true),
            (true, hotsheet_model::AttachmentActorRole::Ai, true),
            (false, hotsheet_model::AttachmentActorRole::Human, false),
        ] {
            let note_id = Ulid::new();
            let ticket = add_note_with_metadata(
                &store,
                &id,
                note_id,
                ts("2026-12-08T01:00:00Z"),
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: explicit,
                    actor: actor(role),
                    ..Default::default()
                },
                heading.into(),
            )
            .unwrap();
            let note = ticket.notes.iter().find(|n| n.id == note_id).unwrap();
            assert_eq!(note.kind, NoteKind::Regular, "never inferred");
            assert!(!ticket.feedback_needed());
            let expected: Vec<&str> = if warns {
                vec![UNFLAGGED_FEEDBACK_PROMPT_WARNING]
            } else {
                vec![]
            };
            assert_eq!(note_feedback_marker_warning(&ticket, &note_id), expected);
            if explicit {
                written = Some(note_id);
            }
        }
        assert!(UNFLAGGED_FEEDBACK_PROMPT_WARNING.contains("--note-kind feedback_needed"));
        let note_id = written.unwrap();
        let corrected = edit_note_with_metadata(
            &store,
            &id,
            &note_id,
            ts("2026-12-08T01:01:00Z"),
            NoteEditInput {
                kind: Some(NoteKind::FeedbackNeeded),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(corrected.feedback_needed());
        assert!(note_feedback_marker_warning(&corrected, &note_id).is_empty());
        // A request that points at a note id instead of restating its questions.
        let cited = edit_note_with_metadata(
            &store,
            &id,
            &note_id,
            ts("2026-12-08T01:02:00Z"),
            NoteEditInput {
                text: Some("Answer the choices from note 01M94BB8BA8WXZAC5235DYZTAV.".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            note_feedback_marker_warning(&cited, &note_id),
            [FEEDBACK_REQUEST_CITES_ID_WARNING]
        );
        assert!(
            note_feedback_warnings(
                NoteKind::FeedbackNeeded,
                true,
                false,
                false,
                "Answer note 01M94BB8BA8WXZAC5235DYZTAV."
            )
            .is_empty(),
            "human requests keep their behavior"
        );
    }

    /// HS2-C1CFSH: the write still succeeds, but the stored explicit regular note that
    /// suppresses a marker yields the warning after an append, after a text-only edit, and
    /// stops yielding it once its kind is corrected.
    #[test]
    fn hs2_c1cfsh_explicit_regular_marker_note_warns_after_append_and_edit() {
        let (_dir, store) = store();
        let id = titled(&store, "Synthetic suppressed prompt").id;
        let note_id = Ulid::new();
        let written = add_note_with_metadata(
            &store,
            &id,
            note_id,
            ts("2026-11-04T01:00:00Z"),
            NoteKind::Regular,
            NoteMetadataInput {
                kind_explicit: true,
                ..Default::default()
            },
            "Plain context first".into(),
        )
        .unwrap();
        assert!(note_feedback_marker_warning(&written, &note_id).is_empty());
        let edited = edit_note_with_metadata(
            &store,
            &id,
            &note_id,
            ts("2026-11-04T01:01:00Z"),
            NoteEditInput {
                text: Some("FEEDBACK NEEDED: which layout?\n\nCHOICE: Wide | Narrow".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!edited.feedback_needed(), "the explicit kind still wins");
        let warnings = note_feedback_marker_warning(&edited, &note_id);
        assert_eq!(warnings, [SUPPRESSED_FEEDBACK_MARKER_WARNING]);
        let warning = &warnings[0];
        assert!(warning.contains("--note-kind feedback_needed"));
        assert!(warning.contains("note_kind \"feedback_needed\""));
        let corrected = edit_note_with_metadata(
            &store,
            &id,
            &note_id,
            ts("2026-11-04T01:02:00Z"),
            NoteEditInput {
                kind: Some(NoteKind::FeedbackNeeded),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(corrected.feedback_needed());
        assert!(note_feedback_marker_warning(&corrected, &note_id).is_empty());
        assert!(note_feedback_marker_warning(&corrected, &Ulid::new()).is_empty());

        let inferred = Ulid::new();
        let legacy = add_note(
            &store,
            &id,
            inferred,
            ts("2026-11-04T01:03:00Z"),
            NoteKind::Regular,
            "FEEDBACK NEEDED: omitted kind infers a request".into(),
        )
        .unwrap();
        assert!(note_feedback_marker_warning(&legacy, &inferred).is_empty());
        assert_eq!(
            suppressed_feedback_marker_warning(NoteKind::Regular, true, true, "FEEDBACK NEEDED"),
            None,
            "a linked reply is intentionally regular"
        );
    }

    #[test]
    fn hs2_cv5nmc_explicit_intent_and_atomic_kind_correction_survive_reload() {
        let (_dir, store) = store();
        let ticket = titled(&store, "Synthetic kind correction");
        let id = ticket.id;
        let note_id = Ulid::new();
        let body = "FEEDBACK NEEDED: implementation prerequisite, not a decision.";
        let created = ts("2026-10-26T01:00:00Z");
        let explicit = add_note_with_metadata(
            &store,
            &id,
            note_id,
            created.clone(),
            NoteKind::Regular,
            NoteMetadataInput {
                kind_explicit: true,
                ..Default::default()
            },
            body.into(),
        )
        .unwrap();
        assert!(!explicit.feedback_needed());
        let loaded = store.read_ticket(&id).unwrap();
        assert_eq!(loaded.notes[0].text, body);
        assert!(loaded.notes[0].kind_explicit);
        assert!(!loaded.feedback_needed());
        let legacy_id = Ulid::new();
        add_note(
            &store,
            &id,
            legacy_id,
            created.clone(),
            NoteKind::Regular,
            body.into(),
        )
        .unwrap();
        assert!(store.read_ticket(&id).unwrap().feedback_needed());
        let corrected = edit_note_with_metadata(
            &store,
            &id,
            &legacy_id,
            ts("2026-10-26T02:00:00Z"),
            NoteEditInput {
                kind: Some(NoteKind::Regular),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!corrected.feedback_needed());
        let note = corrected.notes.iter().find(|n| n.id == legacy_id).unwrap();
        assert_eq!(note.text, body);
        assert_eq!(note.created_at, created);
        assert!(!note.feedback_request);
        assert!(note.kind_explicit);
        let audit = corrected.notes.last().unwrap();
        assert_eq!(audit.kind, NoteKind::Activity);
        assert!(audit.text.contains(&legacy_id.to_string()));
        assert!(!audit.text.contains(body));
        let replay = edit_note_with_metadata(
            &store,
            &id,
            &legacy_id,
            ts("2026-10-26T03:00:00Z"),
            NoteEditInput {
                kind: Some(NoteKind::Regular),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(replay, corrected);
        let request = edit_note_with_metadata(
            &store,
            &id,
            &legacy_id,
            ts("2026-10-26T04:00:00Z"),
            NoteEditInput {
                kind: Some(NoteKind::FeedbackNeeded),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(request.feedback_needed());
        assert!(
            request
                .notes
                .iter()
                .find(|n| n.id == legacy_id)
                .unwrap()
                .feedback_request
        );
        let again = edit_note_with_metadata(
            &store,
            &id,
            &legacy_id,
            ts("2026-10-26T05:00:00Z"),
            NoteEditInput {
                kind: Some(NoteKind::Regular),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!again.feedback_needed());
        assert_eq!(store.read_ticket(&id).unwrap(), again);
    }

    #[test]
    fn add_note_promotes_the_legacy_feedback_prefix_to_the_typed_kind() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();

        let ticket = add_note(
            &store,
            &id,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap(),
            ts("2026-08-19T01:00:00Z"),
            NoteKind::Regular,
            "FEEDBACK NEEDED: choose a layout".into(),
        )
        .unwrap();

        assert_eq!(ticket.notes[0].kind, NoteKind::FeedbackNeeded);
        assert!(store.read_ticket(&id).unwrap().feedback_needed());
    }

    /// HS2-RG6Z9H: an omitted kind infers a request only from a line-start marker. A note
    /// that discusses the marker mid-line stays regular, and each stored kind survives a
    /// reload unchanged (reads never reclassify it).
    #[test]
    fn hs2_rg6z9h_add_note_infers_feedback_only_from_a_line_start_marker() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let add = |note: &str, at: &str, text: &str| {
            add_note(
                &store,
                &id,
                Ulid::from_string(note).unwrap(),
                ts(at),
                NoteKind::Regular,
                text.into(),
            )
            .unwrap()
        };

        let mention = add(
            "01ARZ3NDEKTSV4RRFFQ69G5FB0",
            "2026-08-19T01:00:00Z",
            "Root cause: the FEEDBACK NEEDED rule matched anywhere on a line.",
        );
        assert_eq!(mention.notes[0].kind, NoteKind::Regular);
        assert!(!mention.notes[0].feedback_request);
        assert!(!mention.feedback_needed());
        assert!(note_feedback_marker_warning(&mention, &mention.notes[0].id).is_empty());

        let request = add(
            "01ARZ3NDEKTSV4RRFFQ69G5FB1",
            "2026-08-19T02:00:00Z",
            "Context first.\n\nFEEDBACK NEEDED choose a layout",
        );
        assert_eq!(request.notes[1].kind, NoteKind::FeedbackNeeded);
        assert!(request.notes[1].feedback_request);
        assert!(request.feedback_needed());

        let reloaded = store.read_ticket(&id).unwrap();
        assert_eq!(reloaded, request);
        let kinds: Vec<_> = reloaded.notes.iter().map(|n| n.kind).collect();
        assert_eq!(kinds, vec![NoteKind::Regular, NoteKind::FeedbackNeeded]);
    }

    /// HS2-RG6Z9H: a request stored before this rule from a mid-line mention keeps its
    /// stored kind on read; only the explicit kind correction changes it.
    #[test]
    fn hs2_rg6z9h_stored_mid_line_request_kind_is_not_re_inferred() {
        let (_d, store) = store();
        let ticket = titled(&store, "Synthetic stored request");
        let mut stored = store.read_ticket(&ticket.id).unwrap();
        let note_id = Ulid::new();
        stored.notes.push(Note {
            id: note_id,
            kind: NoteKind::FeedbackNeeded,
            created_at: ts("2026-11-06T00:00:00Z"),
            edited_at: ts("2026-11-06T00:00:00Z"),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: true,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "Discussing the FEEDBACK NEEDED marker mid-line.".into(),
        });
        store.write_ticket(&stored).unwrap();
        let reloaded = store.read_ticket(&ticket.id).unwrap();
        assert_eq!(reloaded.notes[0].kind, NoteKind::FeedbackNeeded);
        assert!(reloaded.feedback_needed());
        let corrected = edit_note_with_metadata(
            &store,
            &ticket.id,
            &note_id,
            ts("2026-11-06T01:00:00Z"),
            NoteEditInput {
                kind: Some(NoteKind::Regular),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!corrected.feedback_needed());
        // The explicit regular note only mentions the marker, so the HS2-C1CFSH warning
        // stays quiet.
        assert!(note_feedback_marker_warning(&corrected, &note_id).is_empty());
    }

    #[test]
    fn add_note_keeps_a_reply_that_only_quotes_the_marker_regular() {
        // HS2-HG7FZ0: answering a feedback request by quoting it back (the inline-reply
        // composer prefixes quoted lines with `> `) must not re-promote the answer to a
        // feedback request, or the ticket would stay stuck in the feedback-needed state.
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        add_note(
            &store,
            &id,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap(),
            ts("2026-08-19T01:00:00Z"),
            NoteKind::FeedbackNeeded,
            "FEEDBACK NEEDED: choose a layout".into(),
        )
        .unwrap();
        assert!(store.read_ticket(&id).unwrap().feedback_needed());

        let ticket = add_note_with_metadata(
            &store,
            &id,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap(),
            ts("2026-08-19T02:00:00Z"),
            NoteKind::Regular,
            NoteMetadataInput {
                response_to: Some("01ARZ3NDEKTSV4RRFFQ69G5FB0".into()),
                ..Default::default()
            },
            "> FEEDBACK NEEDED: choose a layout\n\nUse the compact layout.".into(),
        )
        .unwrap();
        assert_eq!(ticket.notes[1].kind, NoteKind::Regular);
        assert!(!store.read_ticket(&id).unwrap().feedback_needed());
    }

    #[test]
    fn hs2_vbfszj_response_to_accepts_exactly_the_presented_feedback_requests() {
        let (_dir, store) = store();
        let ticket = titled(&store, "Synthetic legacy feedback target");
        let id = ticket.id;
        let other = titled(&store, "Synthetic other ticket").id;
        let legacy = Ulid::new();
        let explicit = Ulid::new();
        let foreign = Ulid::new();
        // Legacy automation stored the marker as an implicit regular note; reads present it as
        // a request, so it must be answerable. An explicit Regular note with the same text is not.
        let mut t = store.read_ticket(&id).unwrap();
        // The explicit note is older, so the legacy request is the latest sequential exchange.
        for (note_id, explicit_kind, at) in [
            (explicit, true, "2026-10-26T00:30:00Z"),
            (legacy, false, "2026-10-26T01:00:00Z"),
        ] {
            t.notes.push(Note {
                id: note_id,
                created_at: ts(at),
                edited_at: ts(at),
                kind: NoteKind::Regular,
                summary: None,
                confidence: None,
                feedback_for: None,
                kind_explicit: explicit_kind,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: None,
                text: "FEEDBACK NEEDED: choose a synthetic option".into(),
            });
        }
        store.write_ticket(&t).unwrap();
        add_note(
            &store,
            &other,
            foreign,
            ts("2026-10-26T01:00:00Z"),
            NoteKind::FeedbackNeeded,
            "FEEDBACK NEEDED: elsewhere".into(),
        )
        .unwrap();
        let respond = |target: String| {
            add_note_with_metadata(
                &store,
                &id,
                Ulid::new(),
                ts("2026-10-26T02:00:00Z"),
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: true,
                    response_to: Some(target),
                    ..Default::default()
                },
                "No response needed".into(),
            )
        };
        let rejected = |result: Result<Ticket, StoreError>| {
            matches!(result, Err(StoreError::InvalidFeedbackResponse(_)))
        };
        assert!(rejected(respond(explicit.to_string())));
        assert!(rejected(respond(foreign.to_string())));
        assert!(rejected(respond(Ulid::new().to_string())));
        assert!(store.read_ticket(&id).unwrap().feedback_needed());
        let answered = respond(legacy.to_string()).unwrap();
        assert!(!answered.feedback_needed());
        assert_eq!(answered.notes.last().unwrap().response_to, Some(legacy));
        // A second dismissal of the same, now answered, legacy request stays a valid link.
        assert!(respond(legacy.to_string()).is_ok());
    }

    /// HS2-J4G9GB: one synthetic ticket with two requests, a later decision note, and an
    /// AI author, so every link transition runs against a real store.
    fn response_link_fixture(store: &FsStore) -> (Ulid, Ulid, Ulid, Ulid) {
        let id = titled(store, "Synthetic response link").id;
        let first = Ulid::new();
        let second = Ulid::new();
        let decision = Ulid::new();
        for (note_id, kind, at, text) in [
            (
                first,
                NoteKind::FeedbackNeeded,
                "2026-11-01T00:00:00Z",
                "FEEDBACK NEEDED: first synthetic question",
            ),
            (
                second,
                NoteKind::FeedbackNeeded,
                "2026-11-01T01:00:00Z",
                "FEEDBACK NEEDED: second synthetic question",
            ),
            (
                decision,
                NoteKind::Regular,
                "2026-11-01T02:00:00Z",
                "Synthetic decision: option A",
            ),
        ] {
            add_note_with_metadata(
                store,
                &id,
                note_id,
                ts(at),
                kind,
                NoteMetadataInput {
                    kind_explicit: true,
                    actor: Some(hotsheet_model::NoteActor {
                        role: hotsheet_model::AttachmentActorRole::Ai,
                        id: Some("synthetic-agent".into()),
                        on_behalf_of: None,
                    }),
                    ..Default::default()
                },
                text.into(),
            )
            .unwrap();
        }
        (id, first, second, decision)
    }

    fn link_edit(
        request: Option<&Ulid>,
        role: hotsheet_model::AttachmentActorRole,
    ) -> NoteEditInput {
        NoteEditInput {
            response_to: Some(request.map(Ulid::to_string)),
            actor: Some(hotsheet_model::NoteActor {
                role,
                id: None,
                on_behalf_of: None,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn hs2_j4g9gb_link_relink_repeat_and_unlink_an_existing_note() {
        use hotsheet_model::AttachmentActorRole::{Ai, Human};
        let (_dir, store) = store();
        let (id, first, second, decision) = response_link_fixture(&store);
        let open = store.read_ticket(&id).unwrap();
        assert!(open.feedback_needed());

        // Link: the existing decision answers the first request without a new note.
        let linked = edit_note_with_metadata(
            &store,
            &id,
            &decision,
            ts("2026-11-02T00:00:00Z"),
            link_edit(Some(&first), Human),
        )
        .unwrap();
        let note = linked
            .notes
            .iter()
            .find(|note| note.id == decision)
            .unwrap();
        assert_eq!(note.response_to, Some(first));
        assert_eq!(note.text, "Synthetic decision: option A");
        assert_eq!(note.edited_at.as_str(), "2026-11-02T00:00:00Z");
        assert!(
            note.human_edited,
            "a human link of AI text is human provenance"
        );
        assert_eq!(note.actor.as_ref().unwrap().role, Ai);
        assert_eq!(linked.notes.len(), open.notes.len(), "no reply is appended");
        assert!(linked.feedback_needed(), "the second request is still open");

        // Already linked: the same link is idempotent and writes nothing.
        let repeat = edit_note_with_metadata(
            &store,
            &id,
            &decision,
            ts("2026-11-03T00:00:00Z"),
            link_edit(Some(&first), Human),
        )
        .unwrap();
        assert_eq!(repeat, linked);
        assert_eq!(store.read_ticket(&id).unwrap(), linked);

        // Relink: the note moves to the second request, reopening the first.
        let relinked = edit_note_with_metadata(
            &store,
            &id,
            &decision,
            ts("2026-11-04T00:00:00Z"),
            link_edit(Some(&second), Ai),
        )
        .unwrap();
        let note = relinked
            .notes
            .iter()
            .find(|note| note.id == decision)
            .unwrap();
        assert_eq!(note.response_to, Some(second));
        assert!(relinked.feedback_needed(), "the first request reopens");
        let report = hotsheet_model::note_doctor::diagnose_notes(&relinked, None);
        assert!(
            !report
                .findings
                .iter()
                .any(|finding| finding.id == "orphaned_response")
        );

        // Unlink, then unlink again (a no-op), then empty-then-refill.
        let unlinked = edit_note_with_metadata(
            &store,
            &id,
            &decision,
            ts("2026-11-05T00:00:00Z"),
            link_edit(None, Human),
        )
        .unwrap();
        assert_eq!(
            unlinked
                .notes
                .iter()
                .find(|note| note.id == decision)
                .unwrap()
                .response_to,
            None
        );
        let again = edit_note_with_metadata(
            &store,
            &id,
            &decision,
            ts("2026-11-06T00:00:00Z"),
            link_edit(None, Human),
        )
        .unwrap();
        assert_eq!(again, unlinked);
        let refilled = edit_note_with_metadata(
            &store,
            &id,
            &decision,
            ts("2026-11-07T00:00:00Z"),
            link_edit(Some(&first), Human),
        )
        .unwrap();
        assert_eq!(
            refilled
                .notes
                .iter()
                .find(|note| note.id == decision)
                .unwrap()
                .response_to,
            Some(first)
        );
        // Round-trip through the file format keeps the link.
        assert_eq!(store.read_ticket(&id).unwrap(), refilled);
    }

    #[test]
    fn hs2_j4g9gb_refuses_links_that_could_not_answer_the_request() {
        use hotsheet_model::AttachmentActorRole::Human;
        let (_dir, store) = store();
        let (id, first, second, decision) = response_link_fixture(&store);
        let other = titled(&store, "Synthetic other ticket").id;
        let foreign = Ulid::new();
        add_note(
            &store,
            &other,
            foreign,
            ts("2026-11-01T00:00:00Z"),
            NoteKind::FeedbackNeeded,
            "FEEDBACK NEEDED: elsewhere".into(),
        )
        .unwrap();
        let before = store.read_ticket(&id).unwrap();
        let attempt = |note: &Ulid, edit: NoteEditInput| {
            matches!(
                edit_note_with_metadata(&store, &id, note, ts("2026-11-02T00:00:00Z"), edit),
                Err(StoreError::InvalidFeedbackResponse(_))
            )
        };
        // A non-request, a foreign request, an unknown id, and a malformed id.
        assert!(attempt(&decision, link_edit(Some(&decision), Human)));
        assert!(attempt(&decision, link_edit(Some(&foreign), Human)));
        assert!(attempt(&decision, link_edit(Some(&Ulid::new()), Human)));
        assert!(attempt(
            &decision,
            NoteEditInput {
                response_to: Some(Some("not-a-ulid".into())),
                ..Default::default()
            }
        ));
        // A request cannot answer itself or a later request, and only a regular note answers.
        assert!(attempt(&second, link_edit(Some(&second), Human)));
        assert!(attempt(&first, link_edit(Some(&second), Human)));
        assert!(attempt(
            &decision,
            NoteEditInput {
                kind: Some(NoteKind::Activity),
                response_to: Some(Some(first.to_string())),
                ..Default::default()
            }
        ));
        // Nothing changed, including the kind that rode with the refused link.
        assert_eq!(store.read_ticket(&id).unwrap(), before);
    }

    #[test]
    fn hs2_j4g9gb_interleaved_edits_keep_both_the_link_and_the_text() {
        use hotsheet_model::AttachmentActorRole::Human;
        let (_dir, store) = store();
        let (id, first, _second, decision) = response_link_fixture(&store);
        // Writer A corrects the text; writer B, reading before A, links the note. Each
        // transaction rereads the ticket, so neither change is lost.
        edit_note(
            &store,
            &id,
            &decision,
            ts("2026-11-02T00:00:00Z"),
            "Synthetic decision: option B".into(),
        )
        .unwrap();
        let linked = edit_note_with_metadata(
            &store,
            &id,
            &decision,
            ts("2026-11-02T00:01:00Z"),
            link_edit(Some(&first), Human),
        )
        .unwrap();
        let note = linked
            .notes
            .iter()
            .find(|note| note.id == decision)
            .unwrap();
        assert_eq!(note.text, "Synthetic decision: option B");
        assert_eq!(note.response_to, Some(first));
        // A text edit after the link keeps the link.
        let edited = edit_note(
            &store,
            &id,
            &decision,
            ts("2026-11-02T00:02:00Z"),
            "Synthetic decision: option C".into(),
        )
        .unwrap();
        let note = edited
            .notes
            .iter()
            .find(|note| note.id == decision)
            .unwrap();
        assert_eq!(note.response_to, Some(first));
    }

    #[test]
    fn close_duplicate_requires_a_target() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        assert!(matches!(
            close(&store, &id, ts("t1"), CloseReason::Duplicate, None),
            Err(OpError::DuplicateNeedsTarget)
        ));
    }

    #[test]
    fn closing_clears_up_next_and_drops_it_from_the_queue() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("t0"),
            NewTicket {
                title: "queued work".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        let up_next_q = TicketQuery {
            up_next_only: true,
            ..Default::default()
        };
        assert_eq!(
            query(&store, &up_next_q).unwrap().len(),
            1,
            "queued to start"
        );

        // close() clears up_next even though it leaves the status field untouched.
        let c = close(&store, &id, ts("t1"), CloseReason::Completed, None).unwrap();
        assert!(!c.up_next, "closing clears up_next");
        assert!(
            query(&store, &up_next_q).unwrap().is_empty(),
            "a closed ticket is off the Up Next queue"
        );
    }

    #[test]
    fn moving_out_of_active_clears_up_next_but_started_keeps_it() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("t0"),
            NewTicket {
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();

        // Moving to `started` (still active) keeps the ticket Up Next.
        let s = update(
            &store,
            &id,
            ts("t1"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(s.up_next, "started is active → still Up Next");

        // Moving to any non-active status clears it — even if the same patch re-sets it.
        let done = update(
            &store,
            &id,
            ts("t2"),
            TicketPatch {
                status: Some(Status::Completed),
                up_next: Some(true), // ignored: leaving active always wins
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!done.up_next, "completed is not active → up_next cleared");

        // A later attempt to queue an already-inactive ticket is normalized too, even
        // when the patch does not include a status transition.
        let still_done = update(
            &store,
            &id,
            ts("t3"),
            TicketPatch {
                up_next: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!still_done.up_next);
        assert!(
            query(
                &store,
                &TicketQuery {
                    up_next_only: true,
                    ..Default::default()
                }
            )
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn up_next_only_preserves_updated_at_across_adversarial_status_transitions() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "Stable chronology".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let queued = update(
            &store,
            &id,
            ts("2026-08-19T01:00:00Z"),
            TicketPatch {
                up_next: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(queued.up_next);
        assert_eq!(queued.updated_at.as_str(), "2026-08-19T00:00:00Z");

        let unqueued = update(
            &store,
            &id,
            ts("2026-08-19T02:00:00Z"),
            TicketPatch {
                up_next: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!unqueued.up_next);
        assert_eq!(unqueued.updated_at, queued.updated_at);

        let reprioritized = update(
            &store,
            &id,
            ts("2026-08-19T02:30:00Z"),
            TicketPatch {
                priority: Some(Priority::High),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reprioritized.priority, Priority::High);
        assert_eq!(reprioritized.updated_at, unqueued.updated_at);

        let mixed = update(
            &store,
            &id,
            ts("2026-08-19T03:00:00Z"),
            TicketPatch {
                title: Some("Substantive chronology".into()),
                up_next: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(mixed.up_next);
        assert_eq!(mixed.updated_at.as_str(), "2026-08-19T03:00:00Z");

        let completed = update(
            &store,
            &id,
            ts("2026-08-19T04:00:00Z"),
            TicketPatch {
                status: Some(Status::Completed),
                up_next: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!completed.up_next);
        assert_eq!(completed.updated_at.as_str(), "2026-08-19T04:00:00Z");

        let inactive_requeue = update(
            &store,
            &id,
            ts("2026-08-19T05:00:00Z"),
            TicketPatch {
                up_next: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!inactive_requeue.up_next);
        assert_eq!(inactive_requeue.updated_at, completed.updated_at);

        let reopened = update(
            &store,
            &id,
            ts("2026-08-19T06:00:00Z"),
            TicketPatch {
                status: Some(Status::Started),
                up_next: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(reopened.up_next);
        assert_eq!(reopened.updated_at.as_str(), "2026-08-19T06:00:00Z");

        let no_op_substantive_patch = update(
            &store,
            &id,
            ts("2026-08-19T07:00:00Z"),
            TicketPatch {
                title: Some(reopened.title.clone()),
                up_next: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(no_op_substantive_patch.updated_at, reopened.updated_at);
    }

    fn store_pfx(prefix: &str) -> (tempfile::TempDir, FsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new(prefix)).unwrap();
        (dir, store)
    }

    #[test]
    fn copy_makes_a_fresh_ticket_in_the_destination() {
        let (_sd, src) = store_pfx("HS");
        let (_dd, dest) = store_pfx("SEC");
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &src,
            id,
            "HS",
            ts("t0"),
            NewTicket {
                title: "idea".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        // A started/claimed source ticket — the copy must reset that.
        update(
            &src,
            &id,
            ts("t1"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        claim(
            &src,
            &id,
            &ts("2026-08-19T00:10:00Z"),
            ts("2026-08-19T00:40:00Z"),
            "copy-source-worker",
            None,
        )
        .unwrap();
        let attachment_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        src.write_attachment(
            &id,
            attachment_id,
            ts("2026-08-26T00:00:00Z"),
            "proof.txt",
            b"proof",
        )
        .unwrap();

        let new_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB7").unwrap();
        let copy = copy_ticket(&src, &dest, &id, new_id, ts("t2")).unwrap();

        assert_eq!(copy.id, new_id, "new ULID");
        assert!(copy.slug.starts_with("SEC-"), "destination prefix slug");
        assert_eq!(copy.copied_from, Some(id), "records provenance");
        assert_eq!(copy.title, "idea", "content carried over");
        assert_eq!(
            copy.status,
            Status::NotStarted,
            "fresh copy resets workflow"
        );
        assert!(!copy.up_next);
        assert_eq!(copy.claim_count, 0);
        assert!(copy.claim_history.is_empty());
        // Source untouched (still present, still started).
        assert_eq!(src.read_ticket(&id).unwrap().status, Status::Started);
        // The copy is a real ticket in the destination.
        assert_eq!(dest.read_ticket(&new_id).unwrap().slug, copy.slug);
        assert_eq!(copy.attachments[0].id, attachment_id);
        assert_eq!(
            copy.attachments[0].created_at.as_str(),
            "2026-08-26T00:00:00Z"
        );
        assert_eq!(
            std::fs::read(
                dest.attachment_dir(&new_id)
                    .join(attachment_id.to_string())
                    .join("proof.txt")
            )
            .unwrap(),
            b"proof"
        );
    }

    /// HS2-BY7MKY: a copy and a move tombstone never carry the source's live claim: the
    /// holder, lease, ETA, worker label and host all clear together (docs/17).
    #[test]
    fn hs2_by7mky_copy_and_move_tombstone_clear_every_claim_field() {
        let (_sd, src) = store_pfx("HS");
        let (_dd, dest) = store_pfx("SEC");
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &src,
            id,
            "HS",
            ts("2026-10-06T00:00:00Z"),
            NewTicket {
                title: "claimed".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let claimed = claim_with_eta(
            &src,
            &id,
            &ts("2026-10-06T00:01:00Z"),
            ts("2026-10-06T00:31:00Z"),
            "agent-1",
            Some("Agent One".into()),
            Some(ts("2026-10-06T00:20:00Z")),
        )
        .unwrap();
        assert!(claimed.claim_eta_at.is_some() && claimed.worker_label.is_some());
        let no_claim = |ticket: &Ticket, what: &str| {
            assert_eq!(ticket.claimed_by, None, "{what}");
            assert_eq!(ticket.claim_lease_expires_at, None, "{what}");
            assert_eq!(ticket.claim_eta_at, None, "{what}");
            assert_eq!(ticket.worker_label, None, "{what}");
            assert_eq!(ticket.claim_host, None, "{what}");
        };
        let copy_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB9").unwrap();
        let copy = copy_ticket(&src, &dest, &id, copy_id, ts("2026-10-06T00:02:00Z")).unwrap();
        no_claim(&copy, "returned copy");
        no_claim(&dest.read_ticket(&copy_id).unwrap(), "stored copy");
        let out = move_ticket(&src, &dest, &id, ts("2026-10-06T00:03:00Z")).unwrap();
        no_claim(&out.tombstone, "returned tombstone");
        no_claim(&src.read_ticket(&id).unwrap(), "stored tombstone");
    }

    #[test]
    fn move_keeps_the_ulid_and_leaves_a_tombstone() {
        let (_sd, src) = store_pfx("HS");
        let (_dd, dest) = store_pfx("SEC");
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(
            &src,
            id,
            "HS",
            ts("t0"),
            NewTicket {
                title: "portable".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let attachment_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        src.write_attachment(
            &id,
            attachment_id,
            ts("2026-08-26T00:00:00Z"),
            "move.txt",
            b"move",
        )
        .unwrap();

        let out = move_ticket(&src, &dest, &id, ts("t3")).unwrap();

        // Destination: SAME ULID (references survive), destination slug, live.
        assert_eq!(out.moved.id, id);
        assert!(out.moved.slug.starts_with("SEC-"));
        assert_eq!(out.moved.status, Status::NotStarted);
        assert_eq!(dest.read_ticket(&id).unwrap().title, "portable");
        assert_eq!(out.moved.attachments[0].id, attachment_id);
        assert_eq!(
            out.moved.attachments[0].created_at.as_str(),
            "2026-08-26T00:00:00Z"
        );
        assert!(
            dest.attachment_dir(&id)
                .join(attachment_id.to_string())
                .join("move.txt")
                .is_file()
        );
        // Source: a moved tombstone pointing at the destination.
        let tomb = src.read_ticket(&id).unwrap();
        assert_eq!(tomb.status, Status::Moved);
        // HS2-TM3JDS: the pointer is the destination's durable identity, never a path.
        assert_eq!(
            tomb.moved_to_store,
            dest.metadata().unwrap().instance_id,
            "the destination's instance id"
        );
        assert!(tomb.moved_at.is_some());
        assert_eq!(out.tombstone.status, Status::Moved);
    }

    /// HS2-6PDA6C: a refused precondition writes nothing (no assignee replaced, no review
    /// request removed, `updated_at` unchanged); a passing one applies the whole change.
    #[test]
    fn hs2_6pda6c_assign_if_writes_nothing_when_its_precondition_refuses() {
        use hotsheet_model::{ReviewKind, ReviewRequest};
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        let base = assign(
            &store,
            &id,
            ts("t1"),
            Some(vec!["dana@x.co".into()]),
            vec![ReviewRequest {
                who: "rev@x.co".into(),
                kind: ReviewKind::Review,
                by: Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap(),
                at: ts("t1"),
                requested_by: None,
            }],
        )
        .unwrap();
        let refused = assign_if(
            &store,
            &id,
            ts("t2"),
            Some(vec!["alex@x.co".into()]),
            Vec::new(),
            &["rev@x.co".to_owned()],
            |current| {
                assert_eq!(current.updated_at, base.updated_at);
                Err(StoreError::from(std::io::Error::other("stale")))
            },
        );
        assert!(refused.is_err());
        let unchanged = store.read_ticket(&id).unwrap();
        assert_eq!(unchanged.assignees, ["dana@x.co"]);
        assert_eq!(unchanged.review_requests.len(), 1);
        assert_eq!(unchanged.updated_at, base.updated_at);
        let applied = assign_if(
            &store,
            &id,
            ts("t3"),
            Some(vec!["dana@x.co".into(), "alex@x.co".into()]),
            Vec::new(),
            &["rev@x.co".to_owned()],
            |_| Ok::<(), StoreError>(()),
        )
        .unwrap();
        assert_eq!(applied.assignees, ["dana@x.co", "alex@x.co"]);
        assert!(applied.review_requests.is_empty());
        assert_eq!(applied.updated_at, ts("t3"));
    }

    /// HS2-GWT24J: review requests are removed explicitly, by request id or by email; the
    /// attention views empty; the removal survives a merge with a clone that kept the
    /// request, and a request that clone added concurrently survives too.
    #[test]
    fn hs2_gwt24j_review_requests_are_removed_and_the_removal_merges() {
        use hotsheet_model::{ReviewKind, ReviewRequest};
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        let review = |who: &str, uid: &str| ReviewRequest {
            who: who.into(),
            kind: ReviewKind::Feedback,
            by: Ulid::from_string(uid).unwrap(),
            at: ts("t1"),
            requested_by: Some("alex@x.co".into()),
        };
        let base = assign(
            &store,
            &id,
            ts("t1"),
            None,
            vec![
                review("dana@x.co", "01ARZ3NDEKTSV4RRFFQ69G5FB0"),
                review("dana@x.co", "01ARZ3NDEKTSV4RRFFQ69G5FB1"),
                review("sam@x.co", "01ARZ3NDEKTSV4RRFFQ69G5FB2"),
            ],
        )
        .unwrap();
        let waiting = |who: &str| {
            let requested = query(
                &store,
                &TicketQuery {
                    review_requested: Some(who.into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .len();
            let needs = query(
                &store,
                &TicketQuery {
                    review_requested: Some(who.into()),
                    needs_review: Some(true),
                    ..Default::default()
                },
            )
            .unwrap()
            .len();
            (requested, needs)
        };
        assert_eq!(waiting("dana@x.co"), (1, 1));

        // By id: one request goes; the person's other request keeps the ticket listed.
        let t = assign_changes(
            &store,
            &id,
            ts("t2"),
            None,
            Vec::new(),
            &["01ARZ3NDEKTSV4RRFFQ69G5FB0".into()],
        )
        .unwrap();
        assert_eq!(t.review_requests.len(), 2);
        assert_eq!(waiting("dana@x.co"), (1, 1));

        // By email, case-insensitive: every request for that person goes, the view empties.
        let t = assign_changes(
            &store,
            &id,
            ts("t3"),
            None,
            Vec::new(),
            &["Dana@X.co".into()],
        )
        .unwrap();
        assert_eq!(
            t.review_requests
                .iter()
                .map(|r| r.who.as_str())
                .collect::<Vec<_>>(),
            ["sam@x.co"]
        );
        assert_eq!(waiting("dana@x.co"), (0, 0));
        assert_eq!(waiting("sam@x.co"), (1, 1));

        // Repeating the clear is a no-op; assignees are untouched by a removal.
        let again = assign_changes(
            &store,
            &id,
            ts("t4"),
            None,
            Vec::new(),
            &["dana@x.co".into()],
        )
        .unwrap();
        assert_eq!(again.review_requests, t.review_requests);

        // Removals apply before additions: one call replaces Sam's request.
        let replaced = assign_changes(
            &store,
            &id,
            ts("t5"),
            Some(vec!["dana@x.co".into()]),
            vec![review("sam@x.co", "01ARZ3NDEKTSV4RRFFQ69G5FB3")],
            &["sam@x.co".into()],
        )
        .unwrap();
        assert_eq!(replaced.assignees, ["dana@x.co"]);
        assert_eq!(
            replaced
                .review_requests
                .iter()
                .map(|r| r.by.to_string())
                .collect::<Vec<_>>(),
            ["01ARZ3NDEKTSV4RRFFQ69G5FB3"]
        );

        // Across clones: ours removed Dana's requests; theirs kept them and added Kim's.
        let mut theirs = base.clone();
        theirs
            .review_requests
            .push(review("kim@x.co", "01ARZ3NDEKTSV4RRFFQ69G5FB4"));
        theirs.updated_at = ts("t6");
        let merged = crate::merge::merge_tickets(&base, &t, &theirs).ticket;
        let mut who: Vec<_> = merged
            .review_requests
            .iter()
            .map(|r| r.who.as_str())
            .collect();
        who.sort_unstable();
        assert_eq!(who, ["kim@x.co", "sam@x.co"], "the removal stays removed");
    }

    #[test]
    fn assign_sets_people_and_unions_review_requests() {
        use hotsheet_model::{ReviewKind, ReviewRequest};
        let (_d, store) = store();
        crate::git::command()
            .arg("-C")
            .arg(store.root())
            .arg("init")
            .output()
            .unwrap();
        crate::git::command()
            .arg("-C")
            .arg(store.root())
            .args(["config", "user.email", "requester@x.co"])
            .output()
            .unwrap();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();

        let review = |uid: &str| ReviewRequest {
            who: "dana@x.co".into(),
            kind: ReviewKind::Feedback,
            by: Ulid::from_string(uid).unwrap(),
            at: ts("t1"),
            requested_by: None,
        };
        // Assign two people + one review request.
        let t = assign(
            &store,
            &id,
            ts("t1"),
            Some(vec!["alex@x.co".into(), "sam@x.co".into()]),
            vec![review("01ARZ3NDEKTSV4RRFFQ69G5FB0")],
        )
        .unwrap();
        assert_eq!(t.assignees, vec!["alex@x.co", "sam@x.co"]);
        assert_eq!(t.review_requests.len(), 1);
        assert!(t.review_requests[0].requested_by.is_some());

        // Re-assign replaces assignees but ADDS a new review (deduped by `by`).
        let t = assign(
            &store,
            &id,
            ts("t2"),
            Some(vec!["alex@x.co".into()]),
            vec![
                review("01ARZ3NDEKTSV4RRFFQ69G5FB0"), // same `by` → not duplicated
                review("01ARZ3NDEKTSV4RRFFQ69G5FB1"), // new `by` → added
            ],
        )
        .unwrap();
        assert_eq!(t.assignees, vec!["alex@x.co"], "assignees replaced");
        assert_eq!(t.review_requests.len(), 2, "review requests union by `by`");

        let requested = query(
            &store,
            &TicketQuery {
                review_by: t.review_requests[0].requested_by.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(requested.len(), 1, "requester facet is queryable");

        // Filter by assignee.
        let mine = query(
            &store,
            &TicketQuery {
                assignee: Some("alex@x.co".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(mine.len(), 1);
        let theirs = query(
            &store,
            &TicketQuery {
                assignee: Some("nobody@x.co".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(theirs.is_empty());
    }

    #[test]
    fn query_filters_by_close_reason_and_closed() {
        let (_d, store) = store();
        let a = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        let b = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap();
        create(&store, a, "HS", ts("t0"), NewTicket::default()).unwrap();
        create(&store, b, "HS", ts("t0"), NewTicket::default()).unwrap();
        close(&store, &a, ts("t1"), CloseReason::Obsolete, None).unwrap();

        let ids = |q: &TicketQuery| {
            query(&store, q)
                .unwrap()
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        // closed=true selects only the closed one; closed=false only the open one.
        assert_eq!(
            ids(&TicketQuery {
                closed: Some(true),
                ..Default::default()
            }),
            vec![a]
        );
        assert_eq!(
            ids(&TicketQuery {
                closed: Some(false),
                ..Default::default()
            }),
            vec![b]
        );
        // by specific reason.
        assert_eq!(
            ids(&TicketQuery {
                close_reason: Some(CloseReason::Obsolete),
                ..Default::default()
            }),
            vec![a]
        );
        assert!(
            ids(&TicketQuery {
                close_reason: Some(CloseReason::Completed),
                ..Default::default()
            })
            .is_empty()
        );
    }

    #[test]
    fn reopening_clears_the_close_annotation() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let dup = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB9").unwrap();
        create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
        create(&store, dup, "HS", ts("t0"), NewTicket::default()).unwrap();

        let c = close(
            &store,
            &id,
            ts("t1"),
            CloseReason::Duplicate,
            Some(dup.to_string()),
        )
        .unwrap();
        assert!(c.close_reason.is_some() && c.closed_at.is_some() && c.duplicate_of.is_some());

        // Reopening (back to an active status) clears close_reason/closed_at/duplicate_of.
        let r = update(
            &store,
            &id,
            ts("t2"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(r.status, Status::Started);
        assert!(r.close_reason.is_none(), "close_reason cleared on reopen");
        assert!(r.closed_at.is_none(), "closed_at cleared on reopen");
        assert!(r.duplicate_of.is_none(), "duplicate_of cleared on reopen");
    }

    /// The forward half of the invariant (HS2-3XHT9P): closing an **active** ticket
    /// settles its status to `completed`; closing an already-terminal ticket keeps the
    /// terminal status. Walks the state matrix rather than one op from a clean start.
    #[test]
    fn closing_settles_status_and_never_leaves_active_plus_close_reason() {
        let (_d, store) = store();
        let mk = |hex: &str| {
            let id = Ulid::from_string(hex).unwrap();
            create(&store, id, "HS", ts("t0"), NewTicket::default()).unwrap();
            id
        };

        // not_started --close--> completed (+ completed_at stamped).
        let a = mk("01ARZ3NDEKTSV4RRFFQ69G5A00");
        let ca = close(&store, &a, ts("t1"), CloseReason::Obsolete, None).unwrap();
        assert_eq!(ca.status, Status::Completed);
        assert_eq!(ca.close_reason, Some(CloseReason::Obsolete));
        assert!(ca.completed_at.is_some(), "completed_at stamped on close");

        // started --close--> completed.
        let b = mk("01ARZ3NDEKTSV4RRFFQ69G5B00");
        update(
            &store,
            &b,
            ts("t1"),
            TicketPatch {
                status: Some(Status::Started),
                ..Default::default()
            },
        )
        .unwrap();
        let cb = close(&store, &b, ts("t2"), CloseReason::Completed, None).unwrap();
        assert_eq!(cb.status, Status::Completed, "started settles to completed");

        // verified --close--> stays verified (an already-terminal status is NOT downgraded).
        let c = mk("01ARZ3NDEKTSV4RRFFQ69G5C00");
        update(
            &store,
            &c,
            ts("t1"),
            TicketPatch {
                status: Some(Status::Verified),
                ..Default::default()
            },
        )
        .unwrap();
        let cc = close(&store, &c, ts("t2"), CloseReason::Obsolete, None).unwrap();
        assert_eq!(cc.status, Status::Verified, "terminal status preserved");
        assert_eq!(cc.close_reason, Some(CloseReason::Obsolete));

        // Adversarial sequence: close → reopen (clears) → re-close → reopen. The active
        // state must NEVER coexist with a close_reason at any step.
        let d = mk("01ARZ3NDEKTSV4RRFFQ69G5D00");
        let steps: &[(Option<Status>, Option<CloseReason>)] = &[
            (None, Some(CloseReason::Completed)), // close
            (Some(Status::Started), None),        // reopen
            (None, Some(CloseReason::Obsolete)),  // re-close
            (Some(Status::NotStarted), None),     // reopen to not_started
        ];
        for (clock, (set_status, do_close)) in (1..).zip(steps.iter()) {
            let t = if let Some(s) = set_status {
                update(
                    &store,
                    &d,
                    ts(&format!("t{clock}")),
                    TicketPatch {
                        status: Some(*s),
                        ..Default::default()
                    },
                )
                .unwrap()
            } else {
                close(
                    &store,
                    &d,
                    ts(&format!("t{clock}")),
                    do_close.unwrap(),
                    None,
                )
                .unwrap()
            };
            assert!(
                !(t.status.is_active() && t.close_reason.is_some()),
                "invariant violated: status={:?} + close_reason={:?}",
                t.status,
                t.close_reason
            );
        }
    }

    #[test]
    fn claim_next_release_renew() {
        let (_d, store) = store();
        for (i, c) in ["01ARZ3NDEKTSV4RRFFQ69G5FB0", "01ARZ3NDEKTSV4RRFFQ69G5FB1"]
            .iter()
            .enumerate()
        {
            let mut nt = NewTicket {
                title: format!("t{i}"),
                category: "task".into(),
                ..Default::default()
            };
            if i == 1 {
                nt.up_next = true; // preferred
            }
            create(
                &store,
                Ulid::from_string(c).unwrap(),
                "HS",
                ts("2026-08-19T00:00:00Z"),
                nt,
            )
            .unwrap();
        }
        let now = ts("2026-08-19T00:10:00Z");
        let lease = ts("2026-08-19T00:40:00Z");
        let claimed = claim_next(&store, &now, lease.clone(), "w1", None)
            .unwrap()
            .unwrap();
        assert_eq!(claimed.title, "t1", "Up Next is preferred");
        assert_eq!(claimed.claimed_by.as_deref(), Some("w1"));
        assert_eq!(claimed.claim_count, 1);
        assert_eq!(claimed.claim_history.len(), 1);
        assert_eq!(claimed.claim_history[0].kind, ClaimEventKind::Claim);
        assert_eq!(
            claimed.claim_history[0].lease_expires_at,
            Some(lease.clone())
        );

        // wrong worker can't release/renew
        assert!(matches!(
            release(&store, &claimed.id, now.clone(), "w2", false),
            Err(OpError::WrongWorker { .. })
        ));
        assert!(matches!(
            renew(&store, &claimed.id, now.clone(), lease.clone(), "w2"),
            Err(OpError::WrongWorker { .. })
        ));

        // holder renews then releases
        let renewed = renew(&store, &claimed.id, now.clone(), lease.clone(), "w1").unwrap();
        assert_eq!(renewed.claim_history[1].kind, ClaimEventKind::Renew);
        let released = release(&store, &claimed.id, now, "w1", false).unwrap();
        assert!(released.claimed_by.is_none());
        assert_eq!(released.claim_history[2].kind, ClaimEventKind::Release);
        assert!(released.claim_history[2].lease_expires_at.is_none());
    }

    /// HS2-3EZ1GR: renewal transitions a lease must refuse. An unclaimed ticket is
    /// `NotClaimed`; a lease ending at or before now has lapsed (the boundary included);
    /// a new lease must end after the renewal time; and a renewal fenced to an attempt
    /// that the same worker has since replaced is refused, while the live attempt renews.
    /// No refusal writes the ticket.
    #[test]
    fn hs2_3ez1gr_renewal_refuses_unclaimed_lapsed_backdated_and_stale_attempts() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "t".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let now = ts("2026-08-19T00:10:00Z");
        let lease = ts("2026-08-19T00:40:00Z");
        let reason = |result: Result<Ticket, OpError>| match result {
            Err(OpError::ClaimUnavailable { reason, .. }) => reason,
            other => panic!("expected ClaimUnavailable, got {other:?}"),
        };

        assert!(matches!(
            renew(&store, &id, now.clone(), lease.clone(), "w1"),
            Err(OpError::NotClaimed(_))
        ));
        let first = claim(&store, &id, &now, lease.clone(), "w1", None).unwrap();
        let history = first.claim_history.len();

        // The new lease must end strictly after the renewal time.
        for backdated in [now.clone(), ts("2026-08-19T00:05:00Z")] {
            assert_eq!(
                reason(renew(&store, &id, now.clone(), backdated, "w1")),
                "new lease must end after the renewal time"
            );
        }
        // A lease that ends at (or before) the renewal time has lapsed.
        for late in [lease.clone(), ts("2026-08-19T00:41:00Z")] {
            assert_eq!(
                reason(renew(&store, &id, late, ts("2026-08-19T01:30:00Z"), "w1")),
                "lease expired; inspect claim history and claim the exact ticket again"
            );
        }
        assert_eq!(store.read_ticket(&id).unwrap().claim_history.len(), history);

        // The same worker releases and reclaims: the first attempt is fenced out.
        let old_attempt = first.claim_history.last().unwrap().id;
        release(&store, &id, now.clone(), "w1", false).unwrap();
        let second = claim(&store, &id, &now, lease.clone(), "w1", None).unwrap();
        let live_attempt = second.claim_history.last().unwrap().id;
        assert_ne!(old_attempt, live_attempt);
        let later = ts("2026-08-19T00:20:00Z");
        let extended = ts("2026-08-19T00:50:00Z");
        assert_eq!(
            reason(renew_live_attempt_with_clock(
                &store,
                &id,
                "w1",
                &old_attempt,
                || (later.clone(), extended.clone())
            )),
            "claim attempt changed; inspect ownership before continuing"
        );
        assert_eq!(
            store.read_ticket(&id).unwrap().claim_lease_expires_at,
            Some(lease.clone())
        );
        let renewed = renew_live_attempt_with_clock(&store, &id, "w1", &live_attempt, || {
            (later.clone(), extended.clone())
        })
        .unwrap();
        assert_eq!(renewed.claim_lease_expires_at, Some(extended));
        assert_eq!(
            renewed.claim_history.last().unwrap().kind,
            ClaimEventKind::Renew
        );
    }

    /// A claim's ETA (HS2-DQQ0AX) walks the claim lifecycle: set on claim, kept by a plain renew
    /// or holder retry, replaced on re-estimate, reported expired once passed, cleared on
    /// release and completion, and recorded per event in the append-only history.
    #[test]
    fn claim_eta_follows_the_claim_lifecycle() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FD0").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "estimated work".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let lease = ts("2026-08-19T02:00:00Z");

        // Claim with an estimate.
        let claimed = claim_with_eta(
            &store,
            &id,
            &ts("2026-08-19T00:10:00Z"),
            lease.clone(),
            "w1",
            None,
            Some(ts("2026-08-19T00:40:00Z")),
        )
        .unwrap();
        assert_eq!(claimed.claim_eta_at, Some(ts("2026-08-19T00:40:00Z")));
        assert_eq!(
            claimed.claim_history[0].eta_at,
            Some(ts("2026-08-19T00:40:00Z"))
        );
        assert!(!claim_eta_expired(&claimed, &ts("2026-08-19T00:39:59Z")));
        assert!(claim_eta_expired(&claimed, &ts("2026-08-19T00:40:00Z")));

        // A plain renew and an estimate-free holder retry keep it.
        let renewed = renew(&store, &id, ts("2026-08-19T00:20:00Z"), lease.clone(), "w1").unwrap();
        assert_eq!(renewed.claim_eta_at, Some(ts("2026-08-19T00:40:00Z")));
        assert_eq!(
            renewed.claim_history.last().unwrap().eta_at,
            Some(ts("2026-08-19T00:40:00Z"))
        );
        let retried = claim(
            &store,
            &id,
            &ts("2026-08-19T00:21:00Z"),
            lease.clone(),
            "w1",
            None,
        )
        .unwrap();
        assert_eq!(retried.claim_eta_at, Some(ts("2026-08-19T00:40:00Z")));
        assert_eq!(retried.claim_history.len(), renewed.claim_history.len());

        // Past the estimate, renewing with a new one replaces it; a holder retry can too, and
        // records the re-estimate even though the lease is unchanged.
        let late = ts("2026-08-19T00:45:00Z");
        assert!(claim_eta_expired(&retried, &late));
        let re_estimated = renew_with_eta(
            &store,
            &id,
            late.clone(),
            lease.clone(),
            "w1",
            Some(ts("2026-08-19T01:00:00Z")),
        )
        .unwrap();
        assert!(!claim_eta_expired(&re_estimated, &late));
        let retried = claim_with_eta(
            &store,
            &id,
            &ts("2026-08-19T00:46:00Z"),
            lease.clone(),
            "w1",
            None,
            Some(ts("2026-08-19T01:10:00Z")),
        )
        .unwrap();
        assert_eq!(retried.claim_eta_at, Some(ts("2026-08-19T01:10:00Z")));
        assert_eq!(
            retried
                .claim_history
                .iter()
                .map(|event| event.eta_at.as_ref().map(Timestamp::as_str))
                .collect::<Vec<_>>(),
            vec![
                Some("2026-08-19T00:40:00Z"),
                Some("2026-08-19T00:40:00Z"),
                Some("2026-08-19T01:00:00Z"),
                Some("2026-08-19T01:10:00Z"),
            ]
        );

        // Release clears it; a new claim without an estimate has none (no stale carry-over).
        let released = release(&store, &id, ts("2026-08-19T00:50:00Z"), "w1", false).unwrap();
        assert!(released.claim_eta_at.is_none());
        assert!(released.claim_history.last().unwrap().eta_at.is_none());
        assert!(!claim_eta_expired(&released, &ts("2026-08-19T03:00:00Z")));
        let reclaimed = claim(
            &store,
            &id,
            &ts("2026-08-19T00:55:00Z"),
            lease.clone(),
            "w2",
            None,
        )
        .unwrap();
        assert!(reclaimed.claim_eta_at.is_none());

        // An expired lease taken over by another worker replaces the old holder's estimate.
        let taken = claim_with_eta(
            &store,
            &id,
            &ts("2026-08-19T02:30:00Z"),
            ts("2026-08-19T03:00:00Z"),
            "w3",
            None,
            Some(ts("2026-08-19T02:50:00Z")),
        )
        .unwrap();
        assert_eq!(taken.claimed_by.as_deref(), Some("w3"));
        assert_eq!(taken.claim_eta_at, Some(ts("2026-08-19T02:50:00Z")));

        // Completion ends the claim and its estimate.
        let completed = update(
            &store,
            &id,
            ts("2026-08-19T02:40:00Z"),
            TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(completed.claim_eta_at.is_none());
    }

    /// The live claim's start (HS2-XQMDQB) survives renewals and holder retries, and restarts
    /// on a release followed by a new claim or on an expiry takeover by another worker.
    #[test]
    fn claim_started_at_tracks_the_live_holders_latest_claim() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FD1").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "timed work".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let unclaimed = store.read_ticket(&id).unwrap();
        assert_eq!(claim_started_at(&unclaimed), None);
        let lease = ts("2026-08-19T01:00:00Z");
        let first = claim(
            &store,
            &id,
            &ts("2026-08-19T00:10:00Z"),
            lease.clone(),
            "w1",
            None,
        )
        .unwrap();
        assert_eq!(claim_started_at(&first), Some(&ts("2026-08-19T00:10:00Z")));
        renew(&store, &id, ts("2026-08-19T00:20:00Z"), lease.clone(), "w1").unwrap();
        let retried = claim(
            &store,
            &id,
            &ts("2026-08-19T00:25:00Z"),
            lease.clone(),
            "w1",
            None,
        )
        .unwrap();
        assert_eq!(
            claim_started_at(&retried),
            Some(&ts("2026-08-19T00:10:00Z"))
        );
        let released = release(&store, &id, ts("2026-08-19T00:30:00Z"), "w1", false).unwrap();
        assert_eq!(claim_started_at(&released), None);
        let again = claim(
            &store,
            &id,
            &ts("2026-08-19T00:40:00Z"),
            lease.clone(),
            "w1",
            None,
        )
        .unwrap();
        assert_eq!(claim_started_at(&again), Some(&ts("2026-08-19T00:40:00Z")));
        let taken = claim(
            &store,
            &id,
            &ts("2026-08-19T01:30:00Z"),
            ts("2026-08-19T02:00:00Z"),
            "w2",
            None,
        )
        .unwrap();
        assert_eq!(claim_started_at(&taken), Some(&ts("2026-08-19T01:30:00Z")));
    }

    #[test]
    fn claim_eta_parsing_accepts_durations_and_timestamps_within_bounds() {
        let now = ts("2026-08-19T00:00:00Z");
        for (raw, expected) in [
            ("45m", "2026-08-19T00:45:00Z"),
            ("2h", "2026-08-19T02:00:00Z"),
            ("1h30m", "2026-08-19T01:30:00Z"),
            ("1d", "2026-08-20T00:00:00Z"),
            ("90s", "2026-08-19T00:01:30Z"),
            (" 2H ", "2026-08-19T02:00:00Z"),
        ] {
            let parsed = parse_claim_eta(&now, raw).unwrap();
            assert_eq!(
                parsed.chronological_cmp(&ts(expected)),
                Some(Ordering::Equal),
                "{raw}"
            );
        }
        assert_eq!(
            parse_claim_eta(&now, "2026-08-19T03:00:00Z").unwrap(),
            ts("2026-08-19T03:00:00Z")
        );
        for raw in [
            "",
            "soon",
            "45",
            "m",
            "0m",
            "45x",
            "2026-08-18T23:00:00Z",
            "2026-08-19T00:00:00Z",
            "15d",
            "2026-09-30T00:00:00Z",
            "2026-08-19Tgarbage",
        ] {
            assert!(
                matches!(parse_claim_eta(&now, raw), Err(OpError::InvalidEta(_))),
                "{raw:?} should be rejected"
            );
        }
        assert!(parse_claim_eta(&now, "14d").is_ok());
    }

    /// A launcher releases its session's claims when the session exits (HS2-1VAW1C): only
    /// that worker's live claims, idempotently, leaving other workers' claims alone.
    #[test]
    fn release_worker_releases_only_that_workers_claims() {
        let (_d, store) = store();
        let ids: Vec<Ulid> = [
            "01ARZ3NDEKTSV4RRFFQ69G5FC0",
            "01ARZ3NDEKTSV4RRFFQ69G5FC1",
            "01ARZ3NDEKTSV4RRFFQ69G5FC2",
        ]
        .iter()
        .map(|id| Ulid::from_string(id).unwrap())
        .collect();
        for (index, id) in ids.iter().enumerate() {
            create(
                &store,
                *id,
                "HS",
                ts("2026-08-19T00:00:00Z"),
                NewTicket {
                    title: format!("t{index}"),
                    category: "task".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let now = ts("2026-08-19T00:10:00Z");
        let lease = ts("2026-08-19T00:40:00Z");
        claim(&store, &ids[0], &now, lease.clone(), "claude-t1", None).unwrap();
        claim(&store, &ids[1], &now, lease.clone(), "claude-t1", None).unwrap();
        claim(&store, &ids[2], &now, lease, "codex-t2", None).unwrap();

        let mut released: Vec<String> = release_worker(&store, now.clone(), "claude-t1")
            .unwrap()
            .into_iter()
            .map(|ticket| ticket.title)
            .collect();
        released.sort();
        assert_eq!(released, ["t0", "t1"]);
        assert!(store.read_ticket(&ids[0]).unwrap().claimed_by.is_none());
        assert!(store.read_ticket(&ids[1]).unwrap().claimed_by.is_none());
        assert_eq!(
            store.read_ticket(&ids[2]).unwrap().claimed_by.as_deref(),
            Some("codex-t2")
        );
        // Releasing again (a second exit signal) finds nothing and changes nothing.
        assert!(
            release_worker(&store, now.clone(), "claude-t1")
                .unwrap()
                .is_empty()
        );
        // An unknown worker releases nothing.
        assert!(release_worker(&store, now, "nobody").unwrap().is_empty());
    }

    #[test]
    fn hs2_2949ej_legacy_local_exit_releases_only_the_original_claim_projection() {
        let (_d, store) = store();
        let now = ts("2026-08-19T00:10:00Z");
        let id = Ulid::new();
        create(
            &store,
            id,
            "HS",
            now.clone(),
            NewTicket {
                title: "Synthetic legacy claim".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let mut observed = claim(&store, &id, &now, now.plus_minutes(10), "worker", None).unwrap();
        observed.claim_history.clear();
        store.write_ticket(&observed).unwrap();

        let mut changed = observed.clone();
        changed.claim_lease_expires_at = Some(now.plus_minutes(20));
        store.write_ticket(&changed).unwrap();
        assert!(matches!(
            release_legacy_local_claim(&store, &observed, now.clone()).unwrap(),
            AutomaticRelease::Replaced
        ));
        assert_eq!(store.read_ticket(&id).unwrap(), changed);

        let released = release_worker_automatically(&store, now, "worker").unwrap();
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].id, id);
        assert!(released[0].claimed_by.is_none());
        assert_eq!(released[0].claim_history[0].kind, ClaimEventKind::Release);
    }

    #[test]
    fn hs2_2949ej_managed_store_without_a_claim_backend_cannot_auto_release() {
        let directory = tempfile::tempdir().unwrap();
        let mut metadata = crate::StoreMetadata::new("HS");
        metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
        let store = FsStore::init(directory.path(), &metadata).unwrap();
        assert!(claim_gate::ticket_gate(&store).unwrap().is_none());
        let now = ts("2026-08-19T00:10:00Z");
        let id = Ulid::new();
        create(
            &store,
            id,
            "HS",
            now.clone(),
            NewTicket {
                title: "Synthetic unbound managed ticket".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let claimed = claim(&store, &id, &now, now.plus_minutes(10), "worker", None).unwrap();
        let attempt = claim_gate::attempt_id(&claimed, "worker").unwrap();
        assert!(matches!(
            release_automatic(&store, &id, now.clone(), "worker", attempt).unwrap(),
            AutomaticRelease::Unverified
        ));
        assert_eq!(store.read_ticket(&id).unwrap(), claimed);

        let mut legacy = claimed.clone();
        legacy.claim_history.clear();
        store.write_ticket(&legacy).unwrap();
        assert!(
            release_worker_automatically(&store, now.clone(), "worker")
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.read_ticket(&id).unwrap(), legacy);

        store.write_ticket(&claimed).unwrap();
        let cleared = release(&store, &id, now.clone(), "worker", false).unwrap();
        assert!(cleared.claimed_by.is_none());
        assert!(matches!(
            release_automatic(&store, &id, now, "worker", attempt).unwrap(),
            AutomaticRelease::Unverified
        ));
        assert_eq!(store.read_ticket(&id).unwrap(), cleared);
    }

    /// HS2-JRPA23 regression: another ticket that cannot be parsed (a corrupt file, or one
    /// caught mid-write by a concurrent non-atomic writer) used to fail the whole scan, so a
    /// session that ended at the same moment as another kept its claims until lease expiry.
    #[test]
    fn release_worker_skips_an_unreadable_ticket_and_releases_the_rest() {
        let (_d, store) = store();
        let held = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FD0").unwrap();
        let broken = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FD1").unwrap();
        for (id, title) in [(held, "held"), (broken, "mid-write")] {
            create(
                &store,
                id,
                "HS",
                ts("2026-08-19T00:00:00Z"),
                NewTicket {
                    title: title.into(),
                    category: "task".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let now = ts("2026-08-19T00:10:00Z");
        claim(
            &store,
            &held,
            &now,
            ts("2026-08-19T00:40:00Z"),
            "claude-t1",
            None,
        )
        .unwrap();
        // What a reader saw while a truncating writer was mid-write: an empty ticket file.
        let text = broken.to_string();
        let broken_path = store
            .root()
            .join("tickets")
            .join(&text[text.len() - 2..])
            .join(format!("{text}.md"));
        assert!(broken_path.is_file(), "{}", broken_path.display());
        std::fs::write(&broken_path, "").unwrap();
        assert!(store.list_tickets().is_err(), "the strict scan fails here");

        let released = release_worker(&store, now, "claude-t1").unwrap();
        assert_eq!(
            released
                .iter()
                .map(|t| t.title.as_str())
                .collect::<Vec<_>>(),
            ["held"]
        );
        assert!(store.read_ticket(&held).unwrap().claimed_by.is_none());
    }

    #[test]
    fn terminal_status_changes_release_claims_and_heal_legacy_coordination() {
        let (_d, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FA0").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "claimed work".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
        claim(
            &store,
            &id,
            &ts("2026-08-19T00:10:00Z"),
            ts("2026-08-19T01:10:00Z"),
            "worker-1",
            Some("Codex".into()),
        )
        .unwrap();

        let completed = update(
            &store,
            &id,
            ts("2026-08-19T00:20:00Z"),
            TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(completed.claimed_by.is_none());
        assert!(completed.claim_lease_expires_at.is_none());
        assert!(completed.worker_label.is_none());
        assert_eq!(completed.claim_count, 1, "claim history is retained");
        assert_eq!(
            completed
                .claim_history
                .iter()
                .map(|event| event.kind)
                .collect::<Vec<_>>(),
            vec![ClaimEventKind::Claim, ClaimEventKind::Release]
        );

        let mut legacy = completed;
        legacy.claimed_by = Some("stale-worker".into());
        legacy.claim_lease_expires_at = Some(ts("2026-08-19T02:00:00Z"));
        legacy.worker_label = Some("Legacy".into());
        store.write_ticket_committing(&legacy).unwrap();
        let healed = update(
            &store,
            &id,
            ts("2026-08-19T00:30:00Z"),
            TicketPatch {
                title: Some("edited completed work".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(healed.claimed_by.is_none());

        let reopened = update(
            &store,
            &id,
            ts("2026-08-19T00:40:00Z"),
            TicketPatch {
                status: Some(Status::NotStarted),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(reopened.claimed_by.is_none());
    }

    #[test]
    fn exact_claim_is_eligible_holder_idempotent_and_expiry_takeover_safe() {
        let (_d, store) = store();
        let blocker = create(
            &store,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FC0").unwrap(),
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "blocker".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let exact = create(
            &store,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FC1").unwrap(),
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "exact".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let blocked = create(
            &store,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FC2").unwrap(),
            "HS",
            ts("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "blocked".into(),
                category: "task".into(),
                blocked_by: vec![blocker.id],
                ..Default::default()
            },
        )
        .unwrap();
        let blocked = update(
            &store,
            &blocked.id,
            ts("2026-08-19T00:01:00Z"),
            TicketPatch {
                blocked_reason: Some(Some("Waiting for blocker".into())),
                ..Default::default()
            },
        )
        .unwrap();
        let now = ts("2026-08-19T00:10:00Z");
        let first = claim(
            &store,
            &exact.id,
            &now,
            ts("2026-08-19T00:40:00Z"),
            "w1",
            Some("Agent one".into()),
        )
        .unwrap();
        assert_eq!(
            first.status,
            Status::Started,
            "claiming starts durable work"
        );
        assert!(first.notes.iter().any(|note| {
            note.kind == NoteKind::Activity
                && note
                    .text
                    .contains("Status changed from Not Started to Started")
        }));
        assert_eq!(first.claim_count, 1);
        assert_eq!(first.claim_history[0].kind, ClaimEventKind::Claim);

        let retry = claim(
            &store,
            &exact.id,
            &now,
            ts("2026-08-19T00:50:00Z"),
            "w1",
            None,
        )
        .unwrap();
        assert_eq!(
            retry.claim_count, 1,
            "same-holder retry is not a new attempt"
        );
        assert_eq!(retry.worker_label.as_deref(), Some("Agent one"));
        assert_eq!(
            retry.claim_lease_expires_at.as_ref().unwrap().as_str(),
            "2026-08-19T00:50:00Z"
        );
        assert_eq!(retry.claim_history[1].kind, ClaimEventKind::Renew);
        assert_eq!(
            retry.claim_history[1]
                .lease_expires_at
                .as_ref()
                .unwrap()
                .as_str(),
            "2026-08-19T00:50:00Z"
        );
        assert!(matches!(
            claim(
                &store,
                &exact.id,
                &now,
                ts("2026-08-19T01:00:00Z"),
                "w2",
                None
            ),
            Err(OpError::WrongWorker { .. })
        ));

        let takeover = claim(
            &store,
            &exact.id,
            &ts("2026-08-19T00:51:00Z"),
            ts("2026-08-19T01:21:00Z"),
            "w2",
            Some("Agent two".into()),
        )
        .unwrap();
        assert_eq!(takeover.claimed_by.as_deref(), Some("w2"));
        assert_eq!(takeover.claim_count, 2);
        assert_eq!(
            takeover
                .claim_history
                .iter()
                .map(|event| (event.kind, event.worker.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (ClaimEventKind::Claim, "w1"),
                (ClaimEventKind::Renew, "w1"),
                (ClaimEventKind::Claim, "w2"),
            ]
        );
        assert_eq!(
            takeover.claim_history[1]
                .lease_expires_at
                .as_ref()
                .unwrap()
                .as_str(),
            "2026-08-19T00:50:00Z",
            "an expired holder's exact end remains its final lease deadline"
        );
        // HS2-BAK4BC: a blocked reason is a re-evaluable note, not a claim fence.
        let claimed_blocked = claim(
            &store,
            &blocked.id,
            &now,
            ts("2026-08-19T00:40:00Z"),
            "w1",
            None,
        )
        .unwrap();
        assert_eq!(claimed_blocked.claimed_by.as_deref(), Some("w1"));
        assert_eq!(claimed_blocked.status, Status::Started);
        assert_eq!(
            claimed_blocked.blocked_reason.as_deref(),
            Some("Waiting for blocker"),
            "claiming keeps the reason for the holder to re-evaluate"
        );
        assert_eq!(claimed_blocked.blocked_by, vec![blocker.id]);
        let completed = update(
            &store,
            &blocker.id,
            ts("2026-08-19T00:11:00Z"),
            TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(matches!(
            claim(
                &store,
                &completed.id,
                &now,
                ts("2026-08-19T00:40:00Z"),
                "w1",
                None
            ),
            Err(OpError::ClaimUnavailable {
                reason: "ticket is not open",
                ..
            })
        ));
    }
}

#[cfg(test)]
#[path = "ops/claim_next_across_tests.rs"]
mod claim_next_across_tests;

#[cfg(test)]
#[path = "ops/claim_next_assignee_tests.rs"]
mod claim_next_assignee_tests;

#[cfg(test)]
#[path = "ops/claim_blocked_tests.rs"]
mod claim_blocked_tests;
#[cfg(test)]
#[path = "ops/claim_status_tests.rs"]
mod claim_status_tests;

#[cfg(test)]
#[path = "ops/precondition_tests.rs"]
mod precondition_tests;

#[cfg(test)]
#[path = "ops/transfer_tests.rs"]
mod transfer_tests;
