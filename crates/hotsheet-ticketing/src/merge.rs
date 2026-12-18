//! The **semantic 3-way merge** for ticket files (`docs/02` §2.7, HS2-18) — the core
//! logic behind the `hotsheet merge-driver` git driver. It merges two versions of one
//! ticket against their common ancestor **field by field**, so git never dumps
//! `<<<<<<<` markers over structured data:
//!
//! - **Scalars** (title/status/priority/…/close fields): if only one side changed a field
//!   vs. base, take that side; if both changed it, the side with the newer `updated_at`
//!   wins (last-writer-wins per field) — never a conflict.
//! - **Sets** (`tags`, `blocked_by`, `assignees`): 3-way **set union**, honoring a
//!   base-relative delete (an item removed on one side and untouched on the other stays
//!   removed).
//! - **Notes**: **union by note ULID**, ordered by creation time and then ULID.
//!   A note edited on both sides resolves by its newest edit timestamp.
//! - **Body** (`details` prose): if only one side changed it, take that side; if **both**
//!   changed it, the caller runs a plain text 3-way merge on just the body — the only place
//!   a human-visible conflict can still surface.
//!
//! This module is **pure** (no I/O): the effectful driver (read files, run the body text
//! merge, write the result) lives in `hotsheet-cli`. Kept pure so it is proptest-tested.

use std::collections::BTreeMap;

use hotsheet_model::{Attachment, ClaimEvent, Note, Status, Ticket};

/// How the `details` body resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyMerge {
    /// Only one side (or neither) changed the body — resolved to this text, no conflict.
    Resolved(String),
    /// Both sides changed the body — the caller must run a text 3-way merge on these.
    Conflict {
        base: String,
        ours: String,
        theirs: String,
    },
}

/// The result of merging one ticket: the merged ticket (with everything but a conflicting
/// body already resolved) plus how the body resolved.
#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub ticket: Ticket,
    pub body: BodyMerge,
}

impl MergeOutcome {
    /// Whether the body needs a human (both sides rewrote the prose).
    pub fn has_body_conflict(&self) -> bool {
        matches!(self.body, BodyMerge::Conflict { .. })
    }
}

/// Merge `ours` and `theirs` against their common ancestor `base` (`docs/02` §2.7). When a
/// `BodyMerge::Resolved` is returned the ticket's `details` already holds the merged body;
/// on `BodyMerge::Conflict` `details` is left as `ours` for the caller to overwrite with a
/// text-merged (marker-carrying) body.
pub fn merge_tickets(base: &Ticket, ours: &Ticket, theirs: &Ticket) -> MergeOutcome {
    // Ties (equal timestamps) resolve to `ours` — deterministic and stable.
    let ours_wins = ours.updated_at.as_str() >= theirs.updated_at.as_str();

    let mut m = ours.clone();

    // Identity (normally identical across all three — same file).
    m.id = pick3(&base.id, &ours.id, &theirs.id, ours_wins);
    m.slug = pick3(&base.slug, &ours.slug, &theirs.slug, ours_wins);
    m.schema = pick3(&base.schema, &ours.schema, &theirs.schema, ours_wins);

    // Scalars — last-writer-wins per field.
    m.title = pick3(&base.title, &ours.title, &theirs.title, ours_wins);
    m.category = pick3(&base.category, &ours.category, &theirs.category, ours_wins);
    m.priority = pick3(&base.priority, &ours.priority, &theirs.priority, ours_wins);
    m.status = pick3(&base.status, &ours.status, &theirs.status, ours_wins);
    m.started_phase = if m.status == Status::Started {
        pick3(
            &base.started_phase,
            &ours.started_phase,
            &theirs.started_phase,
            ours_wins,
        )
    } else {
        None
    };
    m.up_next = pick3(&base.up_next, &ours.up_next, &theirs.up_next, ours_wins);
    m.blocked_reason = pick3(
        &base.blocked_reason,
        &ours.blocked_reason,
        &theirs.blocked_reason,
        ours_wins,
    );
    // HS2-PDSHNN: one group per ticket, so divergent choices resolve like any scalar.
    m.group = pick3(&base.group, &ours.group, &theirs.group, ours_wins);
    // HS2-A820C1: one milestone per ticket and one own due date, last writer wins.
    m.milestone = pick3(
        &base.milestone,
        &ours.milestone,
        &theirs.milestone,
        ours_wins,
    );
    m.due_on = pick3(&base.due_on, &ours.due_on, &theirs.due_on, ours_wins);
    m.completed_at = pick3(
        &base.completed_at,
        &ours.completed_at,
        &theirs.completed_at,
        ours_wins,
    );
    m.verified_at = pick3(
        &base.verified_at,
        &ours.verified_at,
        &theirs.verified_at,
        ours_wins,
    );

    // Close outcome (all three move together on a close/reopen; still per-field safe).
    m.closed_at = pick3(
        &base.closed_at,
        &ours.closed_at,
        &theirs.closed_at,
        ours_wins,
    );
    m.close_reason = pick3(
        &base.close_reason,
        &ours.close_reason,
        &theirs.close_reason,
        ours_wins,
    );
    m.duplicate_of = pick3(
        &base.duplicate_of,
        &ours.duplicate_of,
        &theirs.duplicate_of,
        ours_wins,
    );

    // Coordination — lease-based and expiring, so newest simply wins (§2.7 note).
    m.claimed_by = pick3(
        &base.claimed_by,
        &ours.claimed_by,
        &theirs.claimed_by,
        ours_wins,
    );
    m.claim_lease_expires_at = pick3(
        &base.claim_lease_expires_at,
        &ours.claim_lease_expires_at,
        &theirs.claim_lease_expires_at,
        ours_wins,
    );
    m.claim_eta_at = pick3(
        &base.claim_eta_at,
        &ours.claim_eta_at,
        &theirs.claim_eta_at,
        ours_wins,
    );
    m.worker_label = pick3(
        &base.worker_label,
        &ours.worker_label,
        &theirs.worker_label,
        ours_wins,
    );
    m.claim_host = pick3(
        &base.claim_host,
        &ours.claim_host,
        &theirs.claim_host,
        ours_wins,
    );
    m.claim_count = pick3(
        &base.claim_count,
        &ours.claim_count,
        &theirs.claim_count,
        ours_wins,
    );
    m.claim_history = merge_claim_history(
        &base.claim_history,
        &ours.claim_history,
        &theirs.claim_history,
        ours_wins,
    );

    // Tombstone / provenance scalars.
    m.moved_to_store = pick3(
        &base.moved_to_store,
        &ours.moved_to_store,
        &theirs.moved_to_store,
        ours_wins,
    );
    m.moved_at = pick3(&base.moved_at, &ours.moved_at, &theirs.moved_at, ours_wins);
    m.copied_from = pick3(
        &base.copied_from,
        &ours.copied_from,
        &theirs.copied_from,
        ours_wins,
    );
    m.transfer_operation_id = pick3(
        &base.transfer_operation_id,
        &ours.transfer_operation_id,
        &theirs.transfer_operation_id,
        ours_wins,
    );
    m.transferred_from = pick3(
        &base.transferred_from,
        &ours.transferred_from,
        &theirs.transferred_from,
        ours_wins,
    );

    // Timestamps: the merged ticket is as fresh as the newest input.
    m.created_at = pick3(
        &base.created_at,
        &ours.created_at,
        &theirs.created_at,
        ours_wins,
    );
    // Write-once creator (HS2-9FPHWY): only creation sets it, so the side that recorded it
    // is the side that changed it from base.
    m.created_by = pick3(
        &base.created_by,
        &ours.created_by,
        &theirs.created_by,
        ours_wins,
    );
    m.updated_at = if ours_wins {
        ours.updated_at.clone()
    } else {
        theirs.updated_at.clone()
    };

    // Sets — 3-way union with base-relative deletes honored.
    m.tags = union3(&base.tags, &ours.tags, &theirs.tags);
    m.blocked_by = union3(&base.blocked_by, &ours.blocked_by, &theirs.blocked_by);
    m.follow_ups = union3(&base.follow_ups, &ours.follow_ups, &theirs.follow_ups);
    m.orchestration_links = merge_orchestration_links(
        &base.orchestration_links,
        &ours.orchestration_links,
        &theirs.orchestration_links,
    );
    m.assignees = union3(&base.assignees, &ours.assignees, &theirs.assignees);

    // Review requests each carry their own ULID (`by`), so — like notes — they **union**:
    // two people adding a reviewer never conflict (docs/10 §10.2, HS2-20). HS2-3154K8:
    // notes, attachments and review requests are base-relative; an id in base that either
    // side removed stays removed, even when the other side edited it ("delete wins").
    m.review_requests = without_deleted(
        merge_reviews(&ours.review_requests, &theirs.review_requests),
        |review| review.by,
        &base.review_requests,
        &ours.review_requests,
        &theirs.review_requests,
    );
    m.external = pick3(&base.external, &ours.external, &theirs.external, ours_wins);
    m.attachments = without_deleted(
        merge_attachments(&ours.attachments, &theirs.attachments, ours_wins),
        |attachment| attachment.id,
        &base.attachments,
        &ours.attachments,
        &theirs.attachments,
    );
    m.extra = pick3(&base.extra, &ours.extra, &theirs.extra, ours_wins);

    // Merge by note id; a note both sides edited merges per field against the base
    // (HS2-HF1H9S). Order by creation time and id.
    m.notes = without_deleted(
        merge_notes(&base.notes, &ours.notes, &theirs.notes),
        |note| note.id,
        &base.notes,
        &ours.notes,
        &theirs.notes,
    );

    // Body prose.
    let body = merge_body(&base.details, &ours.details, &theirs.details);
    if let BodyMerge::Resolved(text) = &body {
        m.details = text.clone();
    }

    MergeOutcome { ticket: m, body }
}

/// Merge two **additions** of one ticket: Git passed an empty base because the file was
/// absent from the common ancestor, for example a ticket rewritten while a replay had its
/// file out of the tree (`docs/02` §2.7, HS2-QR1K8R). Neither side can have deleted
/// anything, so every collection (notes, attachments, review requests, tags, `blocked_by`,
/// follow-ups, assignees, links, claim history) is a plain union (HS2-50ZV9P). Scalars
/// resolve last-writer-wins by `updated_at`, ties to `ours`, as in [`merge_tickets`];
/// two different non-empty bodies are a body conflict for the caller's text merge.
///
/// The ancestor is the side that loses on `updated_at` with every collection and the body
/// emptied: its scalars make the winner's differing fields win, and its empty collections
/// mean no item of either side reads as deleted by the other.
pub fn merge_added_tickets(ours: &Ticket, theirs: &Ticket) -> MergeOutcome {
    let ours_wins = ours.updated_at.as_str() >= theirs.updated_at.as_str();
    let mut base = if ours_wins { theirs } else { ours }.clone();
    base.tags.clear();
    base.blocked_by.clear();
    base.follow_ups.clear();
    base.orchestration_links.clear();
    base.assignees.clear();
    base.review_requests.clear();
    base.attachments.clear();
    base.notes.clear();
    base.claim_history.clear();
    base.details.clear();
    merge_tickets(&base, ours, theirs)
}

/// HS2-3154K8: drop from a merged id-keyed collection every id that `base` held and either
/// side no longer holds. Delete wins over a concurrent edit on the other side; an id added
/// on either side (absent from base) is never treated as deleted.
fn without_deleted<T, K: Ord>(
    merged: Vec<T>,
    id: impl Fn(&T) -> K,
    base: &[T],
    ours: &[T],
    theirs: &[T],
) -> Vec<T> {
    let ids = |side: &[T]| {
        side.iter()
            .map(&id)
            .collect::<std::collections::BTreeSet<K>>()
    };
    let (ours_ids, theirs_ids) = (ids(ours), ids(theirs));
    let deleted: std::collections::BTreeSet<K> = base
        .iter()
        .map(&id)
        .filter(|key| !ours_ids.contains(key) || !theirs_ids.contains(key))
        .collect();
    merged
        .into_iter()
        .filter(|item| !deleted.contains(&id(item)))
        .collect()
}

fn merge_attachments(
    ours: &[Attachment],
    theirs: &[Attachment],
    ours_wins: bool,
) -> Vec<Attachment> {
    let mut by_id: BTreeMap<hotsheet_model::Ulid, Attachment> = BTreeMap::new();
    for attachment in ours.iter().chain(theirs.iter()) {
        by_id
            .entry(attachment.id)
            .and_modify(|current| {
                let candidate_is_ours = ours.iter().any(|item| item == attachment);
                if candidate_is_ours == ours_wins {
                    *current = attachment.clone();
                }
            })
            .or_insert_with(|| attachment.clone());
    }
    let mut attachments: Vec<_> = by_id.into_values().collect();
    attachments.sort_by(|a, b| {
        a.created_at
            .chronological_cmp(&b.created_at)
            .unwrap_or_else(|| a.created_at.as_str().cmp(b.created_at.as_str()))
            .then(a.id.cmp(&b.id))
    });
    attachments
}

/// Claim events are immutable append-only records. Union concurrent histories by event
/// ULID so independent workers cannot erase one another's telemetry during a git merge.
fn merge_claim_history(
    base: &[ClaimEvent],
    ours: &[ClaimEvent],
    theirs: &[ClaimEvent],
    ours_wins: bool,
) -> Vec<ClaimEvent> {
    let mut by_id: BTreeMap<hotsheet_model::Ulid, ClaimEvent> = BTreeMap::new();
    for event in base {
        by_id.insert(event.id, event.clone());
    }
    for (events, preferred) in [(theirs, !ours_wins), (ours, ours_wins)] {
        for event in events {
            // HS2-KKPWYQ: a clone that lost a keyed claim records the holder's attempt under
            // the marker's `hmac-sha256:` digest. The holder's own event for that attempt
            // names its worker id, and that one is kept whichever side is newer, so the
            // holder can still tell the attempt is its own.
            let projection =
                |event: &ClaimEvent| event.worker.starts_with(crate::claim_codec::HMAC_PREFIX);
            match by_id.get(&event.id) {
                Some(kept) if !projection(kept) && projection(event) => {}
                Some(kept) if projection(kept) && !projection(event) => {
                    by_id.insert(event.id, event.clone());
                }
                _ if preferred => {
                    by_id.insert(event.id, event.clone());
                }
                _ => {
                    by_id.entry(event.id).or_insert_with(|| event.clone());
                }
            }
        }
    }
    let mut events: Vec<_> = by_id.into_values().collect();
    events.sort_by(|a, b| {
        a.at.chronological_cmp(&b.at)
            .unwrap_or_else(|| a.at.as_str().cmp(b.at.as_str()))
            .then(a.id.cmp(&b.id))
    });
    events
}

/// 3-way pick for a single scalar: unchanged side wins; both-changed → last-writer-wins.
fn pick3<T: PartialEq + Clone>(base: &T, ours: &T, theirs: &T, ours_wins: bool) -> T {
    if ours == theirs || theirs == base {
        ours.clone() // both agree, or only ours changed → ours
    } else if ours == base {
        theirs.clone() // only theirs changed
    } else if ours_wins {
        ours.clone() // both changed → newer updated_at wins
    } else {
        theirs.clone()
    }
}

/// 3-way set union preserving order (ours first, then theirs-only): an item is kept unless
/// it was present in `base` and removed on a side (a delete beats an untouched keep).
fn union3<T: Clone + PartialEq>(base: &[T], ours: &[T], theirs: &[T]) -> Vec<T> {
    let keep = |x: &T| {
        let removed_ours = base.contains(x) && !ours.contains(x);
        let removed_theirs = base.contains(x) && !theirs.contains(x);
        !removed_ours && !removed_theirs
    };
    let mut out: Vec<T> = Vec::new();
    for x in ours.iter().chain(theirs.iter()) {
        if keep(x) && !out.contains(x) {
            out.push(x.clone());
        }
    }
    out
}

/// HS2-AZ15GA: links union by subject (same target, source and create operation or
/// native id). A link both sides kept merges to the further relation with every known
/// id; a link one side removed stays removed, as for any set.
fn merge_orchestration_links(
    base: &[hotsheet_model::OrchestrationLink],
    ours: &[hotsheet_model::OrchestrationLink],
    theirs: &[hotsheet_model::OrchestrationLink],
) -> Vec<hotsheet_model::OrchestrationLink> {
    let has = |side: &[hotsheet_model::OrchestrationLink],
               link: &hotsheet_model::OrchestrationLink| {
        side.iter().any(|other| other.same_subject(link))
    };
    let mut merged: Vec<hotsheet_model::OrchestrationLink> = Vec::new();
    for link in ours.iter().chain(theirs.iter()) {
        if has(base, link) && (!has(ours, link) || !has(theirs, link)) {
            continue;
        }
        match merged.iter_mut().find(|kept| kept.same_subject(link)) {
            Some(kept) => *kept = kept.merged_with(link),
            None => merged.push(link.clone()),
        }
    }
    merged
}

/// Union notes by ULID, keeping the newest edit for each id.
/// The final order is creation time followed by ULID, including imported notes whose
/// provider-native ids may not encode creation time.
fn merge_notes(base: &[Note], ours: &[Note], theirs: &[Note]) -> Vec<Note> {
    let mut by_id: BTreeMap<hotsheet_model::Ulid, Note> = BTreeMap::new();
    for n in ours.iter().chain(theirs.iter()) {
        by_id
            .entry(n.id)
            .and_modify(|cur| {
                let human_edited = cur.human_edited || n.human_edited;
                match base.iter().find(|b| b.id == n.id) {
                    // HS2-HF1H9S: both sides edited a note both inherited. Merge its fields
                    // against that base, so a link made on one clone survives a text edit on
                    // the other; a field both changed takes the newer edit.
                    Some(b) => *cur = merge_note_fields(b, cur, n),
                    None => {
                        if n.edited_at.as_str() > cur.edited_at.as_str() {
                            *cur = n.clone();
                        }
                    }
                }
                cur.human_edited = human_edited;
            })
            .or_insert_with(|| n.clone());
    }
    let mut notes: Vec<_> = by_id.into_values().collect();
    notes.sort_by(|a, b| {
        a.created_at
            .chronological_cmp(&b.created_at)
            .unwrap_or_else(|| a.created_at.as_str().cmp(b.created_at.as_str()))
            .then(a.id.cmp(&b.id))
    });
    notes
}

/// One note edited on both sides of a merge, field by field against its base
/// (HS2-HF1H9S). Identity, creation time and author never change; `edited_at` is the
/// newer edit. `kind`, `kind_explicit` and `feedback_request` move together, as one
/// classification. Each other field keeps the side that changed it, and a field both
/// sides changed keeps the newer edit, as whole notes did before.
fn merge_note_fields(base: &Note, a: &Note, b: &Note) -> Note {
    let a_wins = a.edited_at.as_str() >= b.edited_at.as_str();
    let class = |n: &Note| (n.kind, n.kind_explicit, n.feedback_request);
    let (kind, kind_explicit, feedback_request) = pick3(&class(base), &class(a), &class(b), a_wins);
    let newer = if a_wins { a } else { b };
    Note {
        id: a.id,
        kind,
        kind_explicit,
        created_at: a.created_at.clone(),
        edited_at: newer.edited_at.clone(),
        summary: pick3(&base.summary, &a.summary, &b.summary, a_wins),
        confidence: pick3(&base.confidence, &a.confidence, &b.confidence, a_wins),
        feedback_for: pick3(&base.feedback_for, &a.feedback_for, &b.feedback_for, a_wins),
        feedback_request,
        response_to: pick3(&base.response_to, &a.response_to, &b.response_to, a_wins),
        ai_feedback: pick3(&base.ai_feedback, &a.ai_feedback, &b.ai_feedback, a_wins),
        human_edited: a.human_edited || b.human_edited,
        actor: pick3(&base.actor, &a.actor, &b.actor, a_wins),
        text: pick3(&base.text, &a.text, &b.text, a_wins),
    }
}

/// Union review requests by their own ULID (`by`), keeping the newer timestamp on a
/// collision, and sort by that id (chronological) — the same clean union as notes.
fn merge_reviews(
    ours: &[hotsheet_model::ReviewRequest],
    theirs: &[hotsheet_model::ReviewRequest],
) -> Vec<hotsheet_model::ReviewRequest> {
    let mut by_id: BTreeMap<hotsheet_model::Ulid, hotsheet_model::ReviewRequest> = BTreeMap::new();
    for r in ours.iter().chain(theirs.iter()) {
        by_id
            .entry(r.by)
            .and_modify(|cur| {
                if r.at.as_str() > cur.at.as_str() {
                    *cur = r.clone();
                }
            })
            .or_insert_with(|| r.clone());
    }
    by_id.into_values().collect()
}

/// Decide the body: take the changed side, or flag a conflict when both changed it.
fn merge_body(base: &str, ours: &str, theirs: &str) -> BodyMerge {
    if ours == theirs || theirs == base {
        BodyMerge::Resolved(ours.to_string())
    } else if ours == base {
        BodyMerge::Resolved(theirs.to_string())
    } else {
        BodyMerge::Conflict {
            base: base.to_string(),
            ours: ours.to_string(),
            theirs: theirs.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_model::{
        ClaimEventKind, Priority, ProjectTicketRef, Status, Ticket, Timestamp, Ulid,
    };

    fn ulid(s: &str) -> Ulid {
        Ulid::from_string(s).unwrap()
    }
    fn ts(s: &str) -> Timestamp {
        Timestamp::from(s)
    }

    fn base_ticket() -> Ticket {
        let mut t = Ticket::new(
            ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"),
            "HS-1",
            "title",
            "bug",
            ts("2026-08-19T00:00:00Z"),
            ts("2026-08-19T00:00:00Z"),
        );
        t.details = "original body".into();
        t.tags = vec!["a".into(), "b".into()];
        t
    }

    /// HS2-AZ15GA: links merge by subject, never duplicate, never move backwards, and
    /// honor a removal made on one side.
    #[test]
    fn hs2_az15ga_orchestration_links_merge_by_subject() {
        use hotsheet_model::{OrchestrationLink, OrchestrationRelation as R};
        let link = |connection: &str, native: Option<&str>, relation, operation: Option<&str>| {
            OrchestrationLink {
                target_id: "01ARZ3NDEKTSV4RRFFQ69G5FC2".into(),
                connection_id: connection.into(),
                native_id: native.map(Into::into),
                relation,
                operation_id: operation.map(Into::into),
            }
        };
        let merged = |base: &Ticket, ours: &Ticket, theirs: &Ticket| {
            merge_tickets(base, ours, theirs).ticket.orchestration_links
        };
        let base = base_ticket();
        // One clone recorded the intent, the other the finished create: one link results.
        let mut ours = base.clone();
        ours.orchestration_links = vec![link("git", None, R::Planned, Some("op-1"))];
        let mut theirs = base.clone();
        theirs.orchestration_links = vec![
            link("git", Some("42"), R::Created, Some("op-1")),
            link("jira", Some("ENG-7"), R::Observed, None),
        ];
        let expected = vec![
            link("git", Some("42"), R::Created, Some("op-1")),
            link("jira", Some("ENG-7"), R::Observed, None),
        ];
        assert_eq!(merged(&base, &ours, &theirs), expected);
        assert_eq!(merged(&base, &theirs, &ours), expected);
        // A later validation on one side survives an untouched other side.
        let mut with_links = base.clone();
        with_links.orchestration_links = expected.clone();
        let mut validated = with_links.clone();
        validated.orchestration_links[1].relation = R::Validated;
        assert_eq!(
            merged(&with_links, &validated, &with_links)[1].relation,
            R::Validated
        );
        assert_eq!(
            merged(&with_links, &with_links, &validated)[1].relation,
            R::Validated
        );
        // A link removed on one side stays removed even though the other kept it.
        let mut unlinked = with_links.clone();
        unlinked.orchestration_links.remove(1);
        assert_eq!(
            merged(&with_links, &unlinked, &validated),
            vec![expected[0].clone()]
        );
        assert_eq!(
            merged(&with_links, &validated, &unlinked),
            vec![expected[0].clone()]
        );
        // Unrelated additions on both sides are both kept.
        let mut a = with_links.clone();
        a.orchestration_links
            .push(link("git", Some("50"), R::Observed, None));
        let mut b = with_links.clone();
        b.orchestration_links
            .push(link("git", None, R::Planned, Some("op-2")));
        assert_eq!(merged(&with_links, &a, &b).len(), 4);
        assert_eq!(merged(&with_links, &with_links, &with_links), expected);
    }

    #[test]
    fn hs2_2z11a5_concurrent_follow_ups_union_without_duplicates() {
        let base = base_ticket();
        let target = |native_id: &str| ProjectTicketRef {
            project_id: "project".into(),
            connection_id: "git-source".into(),
            native_id: native_id.into(),
        };
        let mut ours = base.clone();
        ours.follow_ups = vec![target("one"), target("shared")];
        let mut theirs = base.clone();
        theirs.follow_ups = vec![target("two"), target("shared")];
        let merged = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(merged.follow_ups.len(), 3);
        assert!(merged.follow_ups.contains(&target("one")));
        assert!(merged.follow_ups.contains(&target("two")));
        assert!(merged.follow_ups.contains(&target("shared")));
    }

    #[test]
    fn hs2_9fphwy_creator_survives_an_edit_on_the_other_side() {
        let creator = hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("codex-1".into()),
            on_behalf_of: None,
        };
        let mut base = base_ticket();
        base.created_by = Some(creator.clone());
        // Theirs edits an unrelated field; ours keeps the creator untouched.
        let mut theirs = base.clone();
        theirs.title = "renamed".into();
        theirs.updated_at = ts("2026-08-19T02:00:00Z");
        let merged = merge_tickets(&base, &base.clone(), &theirs).ticket;
        assert_eq!(merged.created_by, Some(creator.clone()));
        assert_eq!(merged.title, "renamed");

        // Whichever side recorded the creator keeps it against a side unchanged from base.
        let unknown = base_ticket();
        let mut recorded = unknown.clone();
        recorded.created_by = Some(creator.clone());
        let merged = merge_tickets(&unknown, &recorded, &unknown).ticket;
        assert_eq!(merged.created_by, Some(creator.clone()));
        let merged = merge_tickets(&unknown, &unknown, &recorded).ticket;
        assert_eq!(merged.created_by, Some(creator));
    }

    #[test]
    fn only_one_side_changed_a_scalar_takes_that_side() {
        let base = base_ticket();
        let mut ours = base.clone();
        ours.status = Status::Started;
        ours.updated_at = ts("2026-08-19T01:00:00Z");
        let theirs = base.clone(); // untouched
        let m = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(m.status, Status::Started);
    }

    #[test]
    fn both_changed_a_scalar_newer_updated_at_wins() {
        let base = base_ticket();
        let mut ours = base.clone();
        ours.priority = Priority::High;
        ours.updated_at = ts("2026-08-19T01:00:00Z");
        let mut theirs = base.clone();
        theirs.priority = Priority::Low;
        theirs.updated_at = ts("2026-08-19T02:00:00Z"); // newer
        let m = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(m.priority, Priority::Low, "the newer side wins");
        assert_eq!(m.updated_at.as_str(), "2026-08-19T02:00:00Z");
    }

    #[test]
    fn hs2_pdshnn_divergent_groups_resolve_like_any_scalar() {
        let base = base_ticket();
        // Only one clone grouped the ticket: that choice survives.
        let mut ours = base.clone();
        ours.group = Some("Sprint".into());
        let m = merge_tickets(&base, &ours, &base.clone()).ticket;
        assert_eq!(m.group.as_deref(), Some("Sprint"));
        let m = merge_tickets(&base, &base.clone(), &ours).ticket;
        assert_eq!(m.group.as_deref(), Some("Sprint"));

        // Two clones chose different groups: the newer side wins, never both.
        let mut theirs = base.clone();
        theirs.group = Some("Backlog cleanup".into());
        theirs.updated_at = ts("2026-08-19T02:00:00Z");
        ours.updated_at = ts("2026-08-19T01:00:00Z");
        let m = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(m.group.as_deref(), Some("Backlog cleanup"));
        let m = merge_tickets(&base, &theirs, &ours).ticket;
        assert_eq!(m.group.as_deref(), Some("Backlog cleanup"));

        // One clone ungrouped while the other left the group alone.
        let grouped = ours.clone();
        let mut cleared = grouped.clone();
        cleared.group = None;
        let m = merge_tickets(&grouped, &cleared, &grouped.clone()).ticket;
        assert_eq!(m.group, None);
        // Both chose the same group: no conflict.
        let m = merge_tickets(&base, &ours, &ours.clone()).ticket;
        assert_eq!(m.group.as_deref(), Some("Sprint"));
    }

    #[test]
    fn hs2_a820c1_milestone_and_due_on_resolve_last_writer_wins() {
        let base = base_ticket();
        // Only one clone linked the ticket: that link survives, from either side.
        let mut ours = base.clone();
        ours.milestone = Some("7K3M9P2QXA".into());
        ours.due_on = Some("2026-12-04".into());
        for m in [
            merge_tickets(&base, &ours, &base.clone()).ticket,
            merge_tickets(&base, &base.clone(), &ours).ticket,
        ] {
            assert_eq!(m.milestone.as_deref(), Some("7K3M9P2QXA"));
            assert_eq!(m.due_on.as_deref(), Some("2026-12-04"));
        }

        // Two clones chose different milestones and dates: the newer side wins whole,
        // so the ticket ends in exactly one milestone.
        let mut theirs = base.clone();
        theirs.milestone = Some("4N8R2T6VWX".into());
        theirs.due_on = Some("2027-01-15".into());
        theirs.updated_at = ts("2026-08-19T02:00:00Z");
        ours.updated_at = ts("2026-08-19T01:00:00Z");
        for m in [
            merge_tickets(&base, &ours, &theirs).ticket,
            merge_tickets(&base, &theirs, &ours).ticket,
        ] {
            assert_eq!(m.milestone.as_deref(), Some("4N8R2T6VWX"));
            assert_eq!(m.due_on.as_deref(), Some("2027-01-15"));
        }

        // A clear on one side and no change on the other: the clear wins.
        let linked = ours.clone();
        let mut cleared = linked.clone();
        cleared.milestone = None;
        cleared.due_on = None;
        let m = merge_tickets(&linked, &linked.clone(), &cleared).ticket;
        assert_eq!((m.milestone, m.due_on), (None, None));
        // Both chose the same values: no conflict.
        let m = merge_tickets(&base, &ours, &ours.clone()).ticket;
        assert_eq!(m.milestone.as_deref(), Some("7K3M9P2QXA"));
    }

    #[test]
    fn tags_union_with_base_relative_delete() {
        let base = base_ticket(); // tags [a, b]
        let mut ours = base.clone();
        ours.tags = vec!["a".into(), "b".into(), "c".into()]; // added c
        let mut theirs = base.clone();
        theirs.tags = vec!["b".into()]; // removed a
        let m = merge_tickets(&base, &ours, &theirs).ticket;
        // a removed on theirs (untouched on ours) → gone; b kept; c added.
        assert_eq!(m.tags, vec!["b".to_string(), "c".to_string()]);
    }

    #[test]
    fn notes_union_by_id_sorted() {
        let base = base_ticket();
        let mut ours = base.clone();
        ours.notes = vec![Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
            kind: hotsheet_model::NoteKind::Regular,
            created_at: ts("2026-08-19T01:00:00Z"),
            edited_at: ts("2026-08-19T01:00:00Z"),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "ours note".into(),
        }];
        let mut theirs = base.clone();
        theirs.notes = vec![Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
            kind: hotsheet_model::NoteKind::Regular,
            created_at: ts("2026-08-19T02:00:00Z"),
            edited_at: ts("2026-08-19T02:00:00Z"),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "theirs note".into(),
        }];
        let m = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(m.notes.len(), 2, "both appends kept");
        assert!(m.notes[0].id < m.notes[1].id, "sorted by id");
    }

    #[test]
    fn concurrent_feedback_request_and_linked_reply_survive_merge() {
        let base = base_ticket();
        let mut ours = base.clone();
        let mut request = Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
            kind: hotsheet_model::NoteKind::FeedbackNeeded,
            created_at: ts("2026-08-19T01:00:00Z"),
            edited_at: ts("2026-08-19T01:00:00Z"),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: true,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "Choose a route".into(),
        };
        ours.notes.push(request.clone());
        let mut theirs = base.clone();
        request.id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1");
        request.kind = hotsheet_model::NoteKind::Regular;
        request.feedback_request = false;
        request.response_to = Some(ours.notes[0].id);
        request.text = "Use A".into();
        theirs.notes.push(request);
        let merged = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(merged.notes.len(), 2);
        assert!(!merged.feedback_needed());
    }

    #[test]
    fn newer_concurrent_note_edit_cannot_clear_human_edit_history() {
        let mut marked = Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
            kind: hotsheet_model::NoteKind::Regular,
            created_at: ts("2026-08-19T01:00:00Z"),
            edited_at: ts("2026-08-19T01:01:00Z"),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: true,
            actor: None,
            text: "human edit".into(),
        };
        let mut later = marked.clone();
        later.edited_at = ts("2026-08-19T01:02:00Z");
        later.human_edited = false;
        later.text = "later edit".into();
        let merged = merge_notes(&[], &[marked.clone()], &[later]);
        assert_eq!(merged[0].text, "later edit");
        assert!(merged[0].human_edited);
        marked.human_edited = false;
        assert!(!merge_notes(&[], &[marked.clone()], &[marked])[0].human_edited);
    }

    /// HS2-HF1H9S: independent edits to different fields of one note both survive; a field
    /// both sides changed keeps the newer edit; a note neither side changed stays as it was.
    #[test]
    fn hs2_hf1h9s_note_fields_merge_against_the_base() {
        let base = Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2"),
            kind: hotsheet_model::NoteKind::Regular,
            created_at: ts("2026-12-16T00:00:00Z"),
            edited_at: ts("2026-12-16T00:00:00Z"),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "Synthetic answer".into(),
        };
        let request = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB3");
        // Clone A links the note as a feedback response; clone B later edits its text.
        let mut linked = base.clone();
        linked.edited_at = ts("2026-12-16T01:00:00Z");
        linked.response_to = Some(request);
        let mut edited = base.clone();
        edited.edited_at = ts("2026-12-16T02:00:00Z");
        edited.text = "Synthetic answer, clarified".into();
        edited.human_edited = true;
        for (ours, theirs) in [(&linked, &edited), (&edited, &linked)] {
            let merged = merge_notes(
                std::slice::from_ref(&base),
                std::slice::from_ref(ours),
                std::slice::from_ref(theirs),
            );
            assert_eq!(merged.len(), 1);
            assert_eq!(merged[0].response_to, Some(request), "the link survives");
            assert_eq!(
                merged[0].text, "Synthetic answer, clarified",
                "the edit survives"
            );
            assert!(merged[0].human_edited);
            assert_eq!(merged[0].edited_at, ts("2026-12-16T02:00:00Z"));
            assert_eq!(merged[0].created_at, base.created_at);
        }

        // Both changed the text: the newer edit wins, and each side's other field survives.
        let mut older = base.clone();
        older.edited_at = ts("2026-12-16T01:00:00Z");
        older.text = "older text".into();
        older.summary = Some("Older summary".into());
        let mut newer = base.clone();
        newer.edited_at = ts("2026-12-16T03:00:00Z");
        newer.text = "newer text".into();
        newer.kind = hotsheet_model::NoteKind::FeedbackNeeded;
        newer.kind_explicit = true;
        newer.feedback_request = true;
        for (ours, theirs) in [(&older, &newer), (&newer, &older)] {
            let merged = merge_notes(
                std::slice::from_ref(&base),
                std::slice::from_ref(ours),
                std::slice::from_ref(theirs),
            );
            assert_eq!(merged[0].text, "newer text");
            assert_eq!(merged[0].summary.as_deref(), Some("Older summary"));
            assert_eq!(merged[0].kind, hotsheet_model::NoteKind::FeedbackNeeded);
            assert!(merged[0].kind_explicit && merged[0].feedback_request);
        }

        // Unchanged on both sides, and a note without a base, keep their whole-note behavior.
        let same = merge_notes(
            std::slice::from_ref(&base),
            std::slice::from_ref(&base),
            std::slice::from_ref(&base),
        );
        assert_eq!(same, vec![base.clone()]);
        let unbased = merge_notes(
            &[],
            std::slice::from_ref(&older),
            std::slice::from_ref(&newer),
        );
        assert_eq!(
            unbased[0].summary, None,
            "no base: the newer whole note wins"
        );
        assert_eq!(unbased[0].text, "newer text");
    }

    #[test]
    fn concurrent_claim_events_union_by_id_in_time_order() {
        let event = |id: &str, worker: &str, at: &str| ClaimEvent {
            eta_at: None,
            id: ulid(id),
            kind: ClaimEventKind::Claim,
            worker: worker.into(),
            at: ts(at),
            lease_expires_at: Some(ts("2026-08-19T03:00:00Z")),
            worker_label: None,
            host: None,
            reason: None,
            holder: None,
        };
        let mut base = base_ticket();
        base.claim_history = vec![event(
            "01ARZ3NDEKTSV4RRFFQ69G5FAZ",
            "base",
            "2026-08-19T00:30:00Z",
        )];
        let mut ours = base.clone();
        ours.claim_history = vec![event(
            "01ARZ3NDEKTSV4RRFFQ69G5FB1",
            "ours",
            "2026-08-19T02:00:00Z",
        )];
        let mut theirs = base.clone();
        theirs.claim_history = vec![event(
            "01ARZ3NDEKTSV4RRFFQ69G5FB0",
            "theirs",
            "2026-08-19T01:00:00Z",
        )];

        let merged = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(merged.claim_history.len(), 3);
        assert_eq!(merged.claim_history[0].worker, "base");
        assert_eq!(merged.claim_history[1].worker, "theirs");
        assert_eq!(merged.claim_history[2].worker, "ours");
    }

    #[test]
    fn concurrent_note_edits_keep_the_latest_edit_and_original_creation() {
        let mut base = base_ticket();
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
        base.notes = vec![Note {
            id,
            kind: hotsheet_model::NoteKind::Activity,
            created_at: ts("2026-08-19T01:00:00Z"),
            edited_at: ts("2026-08-19T01:00:00Z"),
            summary: Some("Started implementation".into()),
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "started".into(),
        }];
        let mut ours = base.clone();
        ours.notes[0].edited_at = ts("2026-08-19T02:00:00Z");
        ours.notes[0].text = "ours".into();
        let mut theirs = base.clone();
        theirs.notes[0].edited_at = ts("2026-08-19T03:00:00Z");
        theirs.notes[0].text = "theirs".into();
        let merged = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(merged.notes[0].text, "theirs");
        assert_eq!(merged.notes[0].created_at.as_str(), "2026-08-19T01:00:00Z");
        assert_eq!(merged.notes[0].edited_at.as_str(), "2026-08-19T03:00:00Z");
    }

    /// HS2-DWTJ43: a note's confidence survives a concurrent text edit, and scored
    /// notes appended on both sides are both kept with their own scores.
    #[test]
    fn merge_preserves_note_confidence_across_edits_and_concurrent_appends() {
        let confidence = |value| Some(hotsheet_model::Confidence::new(value).unwrap());
        let scored = |id: &str, at: &str, value: u64, text: &str| Note {
            id: ulid(id),
            kind: hotsheet_model::NoteKind::Regular,
            created_at: ts(at),
            edited_at: ts(at),
            summary: None,
            confidence: confidence(value),
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: text.into(),
        };
        let mut base = base_ticket();
        base.notes = vec![scored(
            "01ARZ3NDEKTSV4RRFFQ69G5FB0",
            "2026-08-19T01:00:00Z",
            70,
            "done",
        )];
        let mut ours = base.clone();
        ours.notes[0].edited_at = ts("2026-08-19T02:00:00Z");
        ours.notes[0].text = "done, clarified".into();
        ours.notes.push(scored(
            "01ARZ3NDEKTSV4RRFFQ69G5FB1",
            "2026-08-19T02:30:00Z",
            85,
            "ours",
        ));
        let mut theirs = base.clone();
        theirs.notes.push(scored(
            "01ARZ3NDEKTSV4RRFFQ69G5FB2",
            "2026-08-19T03:00:00Z",
            90,
            "theirs",
        ));
        let merged = merge_tickets(&base, &ours, &theirs).ticket;
        let by_text = |text: &str| {
            merged
                .notes
                .iter()
                .find(|note| note.text == text)
                .and_then(|note| note.confidence)
        };
        assert_eq!(merged.notes.len(), 3);
        assert_eq!(by_text("done, clarified"), confidence(70));
        assert_eq!(by_text("ours"), confidence(85));
        assert_eq!(by_text("theirs"), confidence(90));
    }

    #[test]
    fn concurrent_attachment_additions_union_and_same_id_rename_uses_newer_side() {
        let base = base_ticket();
        let shared_id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
        let mut ours = base.clone();
        ours.updated_at = ts("2026-08-19T02:00:00Z");
        ours.attachments = vec![Attachment {
            id: shared_id,
            filename: "ours.png".into(),
            created_at: ts("2026-08-19T01:00:00Z"),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            annotations: Vec::new(),
            crop: None,
        }];
        let mut theirs = base.clone();
        theirs.updated_at = ts("2026-08-19T03:00:00Z");
        theirs.attachments = vec![
            Attachment {
                id: shared_id,
                filename: "renamed.png".into(),
                created_at: ts("2026-08-19T01:00:00Z"),
                batch_id: None,
                batch_label: None,
                actor: None,
                purpose: None,
                annotations: Vec::new(),
                crop: None,
            },
            Attachment {
                id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
                filename: "theirs.txt".into(),
                created_at: ts("2026-08-19T02:00:00Z"),
                batch_id: None,
                batch_label: None,
                actor: None,
                purpose: None,
                annotations: Vec::new(),
                crop: None,
            },
        ];
        let merged = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(merged.attachments.len(), 2);
        assert_eq!(merged.attachments[0].filename, "renamed.png");
        assert_eq!(
            merged.attachments[0].created_at.as_str(),
            "2026-08-19T01:00:00Z"
        );
    }

    #[test]
    fn body_conflict_only_when_both_change_it() {
        let base = base_ticket();
        // one side changes body → resolved
        let mut ours = base.clone();
        ours.details = "ours body".into();
        let one = merge_tickets(&base, &ours, &base.clone());
        assert_eq!(one.body, BodyMerge::Resolved("ours body".into()));
        assert!(!one.has_body_conflict());

        // both change body → conflict, and the caller gets all three versions
        let mut theirs = base.clone();
        theirs.details = "theirs body".into();
        let two = merge_tickets(&base, &ours, &theirs);
        assert!(two.has_body_conflict());
    }

    #[test]
    fn review_requests_union_by_their_own_id() {
        use hotsheet_model::{ReviewKind, ReviewRequest};
        let review = |uid: &str, at: &str| ReviewRequest {
            who: "dana@x.co".into(),
            kind: ReviewKind::Review,
            by: ulid(uid),
            at: ts(at),
            requested_by: None,
        };
        let base = base_ticket();
        let mut ours = base.clone();
        ours.review_requests = vec![review("01ARZ3NDEKTSV4RRFFQ69G5FB0", "2026-08-19T01:00:00Z")];
        let mut theirs = base.clone();
        theirs.review_requests = vec![review("01ARZ3NDEKTSV4RRFFQ69G5FB1", "2026-08-19T02:00:00Z")];
        // Two people each add a reviewer → both kept, no conflict (union by `by`).
        let m = merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(m.review_requests.len(), 2);
        assert!(
            m.review_requests[0].by < m.review_requests[1].by,
            "sorted by id"
        );
    }

    /// HS2-3154K8: notes, attachments and review requests are base-relative. An id in base
    /// that one side removed stays removed whether the other side left it alone or edited it
    /// (the maintainer's "delete wins" rule), on either side; ids new on either side union.
    #[test]
    fn hs2_3154k8_a_one_sided_delete_of_a_note_attachment_or_review_wins() {
        use hotsheet_model::{ReviewKind, ReviewRequest};
        let note = |uid: &str, text: &str, edited: &str| Note {
            id: ulid(uid),
            kind: hotsheet_model::NoteKind::Regular,
            created_at: ts("2026-08-19T01:00:00Z"),
            edited_at: ts(edited),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: text.into(),
        };
        let attachment = |uid: &str, name: &str| Attachment {
            id: ulid(uid),
            filename: name.into(),
            created_at: ts("2026-08-19T01:00:00Z"),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            annotations: Vec::new(),
            crop: None,
        };
        let review = |uid: &str, at: &str| ReviewRequest {
            who: "dana@x.co".into(),
            kind: ReviewKind::Review,
            by: ulid(uid),
            at: ts(at),
            requested_by: None,
        };
        let (kept, gone) = ("01ARZ3NDEKTSV4RRFFQ69G5FB0", "01ARZ3NDEKTSV4RRFFQ69G5FB1");
        let added = "01ARZ3NDEKTSV4RRFFQ69G5FB2";
        let mut base = base_ticket();
        base.notes = vec![
            note(kept, "kept", "2026-08-19T01:00:00Z"),
            note(gone, "gone", "2026-08-19T01:00:00Z"),
        ];
        base.attachments = vec![attachment(kept, "kept.png"), attachment(gone, "gone.png")];
        base.review_requests = vec![
            review(kept, "2026-08-19T01:00:00Z"),
            review(gone, "2026-08-19T01:00:00Z"),
        ];

        // The deleting side removes `gone` from every collection.
        let mut deleting = base.clone();
        deleting.notes.retain(|item| item.id != ulid(gone));
        deleting.attachments.retain(|item| item.id != ulid(gone));
        deleting
            .review_requests
            .retain(|item| item.by != ulid(gone));
        deleting.updated_at = ts("2026-08-19T02:00:00Z");

        // Untouched other side (only the title changed): the delete stands (the reported case).
        let mut retitled = base.clone();
        retitled.title = "renamed".into();
        retitled.updated_at = ts("2026-08-19T03:00:00Z");
        // Concurrently edited other side: delete still wins, and its own addition survives.
        let mut edited = base.clone();
        edited.notes[1] = note(gone, "gone, edited", "2026-08-19T05:00:00Z");
        edited
            .notes
            .push(note(added, "added", "2026-08-19T05:00:00Z"));
        edited.attachments[1].filename = "gone-renamed.png".into();
        edited.attachments.push(attachment(added, "added.png"));
        edited.review_requests[1].at = ts("2026-08-19T05:00:00Z");
        edited
            .review_requests
            .push(review(added, "2026-08-19T05:00:00Z"));
        edited.updated_at = ts("2026-08-19T05:00:00Z");

        for other in [&retitled, &edited] {
            for (ours, theirs) in [(&deleting, other), (other, &deleting)] {
                let m = merge_tickets(&base, ours, theirs).ticket;
                let note_ids: Vec<_> = m.notes.iter().map(|item| item.id).collect();
                let attachment_ids: Vec<_> = m.attachments.iter().map(|item| item.id).collect();
                let review_ids: Vec<_> = m.review_requests.iter().map(|item| item.by).collect();
                for ids in [&note_ids, &attachment_ids, &review_ids] {
                    assert!(ids.contains(&ulid(kept)), "an untouched item is kept");
                    assert!(!ids.contains(&ulid(gone)), "a one-sided delete wins");
                    assert_eq!(
                        ids.contains(&ulid(added)),
                        std::ptr::eq(other, &edited),
                        "a new item from either side unions"
                    );
                }
                if std::ptr::eq(other, &retitled) {
                    assert_eq!(m.title, "renamed", "the scalar edit still merges");
                }
            }
        }

        // Both sides deleted it: gone, with no resurrection from base.
        let m = merge_tickets(&base, &deleting, &deleting.clone()).ticket;
        assert_eq!(m.notes.len(), 1);
        assert_eq!(m.attachments.len(), 1);
        assert_eq!(m.review_requests.len(), 1);
    }

    /// HS2-50ZV9P: two additions of one ticket (an empty Git base) keep everything either
    /// side holds. Each side carries a note, attachment, review request, tag, blocker,
    /// follow-up, assignee and claim event the other lacks, and every one survives, in
    /// either order; the newer side's scalars win; only differing bodies conflict.
    #[test]
    fn hs2_50zv9p_two_additions_union_every_collection() {
        use hotsheet_model::{ReviewKind, ReviewRequest};
        let side = |n: u8, at: &str, title: &str| {
            let id = |tail: &str| ulid(&format!("01ARZ3NDEKTSV4RRFFQ69G5F{tail}{n}"));
            let mut t = base_ticket();
            t.tags = vec![format!("tag-{n}")];
            t.title = title.into();
            t.updated_at = ts(at);
            t.notes = vec![Note {
                id: id("N"),
                kind: hotsheet_model::NoteKind::Regular,
                created_at: ts(at),
                edited_at: ts(at),
                summary: None,
                confidence: None,
                feedback_for: None,
                kind_explicit: false,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: None,
                text: format!("note {n}"),
            }];
            t.attachments = vec![Attachment {
                id: id("A"),
                filename: format!("shot-{n}.png"),
                created_at: ts(at),
                batch_id: None,
                batch_label: None,
                actor: None,
                purpose: None,
                annotations: Vec::new(),
                crop: None,
            }];
            t.review_requests = vec![ReviewRequest {
                who: format!("reviewer-{n}@example.test"),
                kind: ReviewKind::Review,
                by: id("R"),
                at: ts(at),
                requested_by: None,
            }];
            t.blocked_by = vec![id("B")];
            t.follow_ups = vec![ProjectTicketRef {
                project_id: format!("project-{n}"),
                connection_id: "local".into(),
                native_id: id("F").to_string(),
            }];
            t.assignees = vec![format!("person-{n}")];
            t.claim_history = vec![ClaimEvent {
                id: id("C"),
                kind: ClaimEventKind::Claim,
                worker: format!("worker-{n}"),
                at: ts(at),
                lease_expires_at: None,
                eta_at: None,
                worker_label: None,
                host: None,
                reason: None,
                holder: None,
            }];
            t
        };
        let older = side(1, "2026-08-19T02:00:00Z", "older title");
        let newer = side(2, "2026-08-19T03:00:00Z", "newer title");
        for (ours, theirs) in [(&older, &newer), (&newer, &older)] {
            let merged = merge_added_tickets(ours, theirs);
            assert!(!merged.has_body_conflict(), "equal bodies resolve");
            let m = merged.ticket;
            assert_eq!(m.title, "newer title", "the newer scalar wins");
            assert_eq!(m.updated_at, newer.updated_at);
            for one in [&older, &newer] {
                assert!(m.notes.iter().any(|item| item.id == one.notes[0].id));
                assert!(
                    m.attachments
                        .iter()
                        .any(|item| item.id == one.attachments[0].id)
                );
                assert!(
                    m.review_requests
                        .iter()
                        .any(|item| item.by == one.review_requests[0].by)
                );
                assert!(m.tags.contains(&one.tags[0]));
                assert!(m.blocked_by.contains(&one.blocked_by[0]));
                assert!(m.follow_ups.contains(&one.follow_ups[0]));
                assert!(m.assignees.contains(&one.assignees[0]));
                assert!(
                    m.claim_history
                        .iter()
                        .any(|item| item.id == one.claim_history[0].id)
                );
            }
            assert_eq!(m.notes.len(), 2);
            assert_eq!(m.attachments.len(), 2);
            assert_eq!(m.review_requests.len(), 2);
        }

        // Two different bodies are a conflict for the text merge; an empty one is not.
        let mut rewritten = newer.clone();
        rewritten.details = "a different body".into();
        for (ours, theirs) in [(&older, &rewritten), (&rewritten, &older)] {
            assert!(merge_added_tickets(ours, theirs).has_body_conflict());
        }
        let mut empty = older.clone();
        empty.details.clear();
        let merged = merge_added_tickets(&empty, &rewritten);
        assert!(!merged.has_body_conflict());
        assert_eq!(merged.ticket.details, "a different body");

        // Two identical additions merge to that ticket.
        let same = merge_added_tickets(&newer, &newer.clone());
        assert!(!same.has_body_conflict());
        assert_eq!(same.ticket, newer);
    }

    #[test]
    fn merging_identical_sides_is_idempotent() {
        let base = base_ticket();
        let mut x = base.clone();
        x.status = Status::Completed;
        x.tags = vec!["a".into(), "z".into()];
        x.updated_at = ts("2026-08-19T03:00:00Z");
        // merge(base, x, x) == x (no spurious changes)
        let m = merge_tickets(&base, &x, &x).ticket;
        assert_eq!(m.status, x.status);
        assert_eq!(m.tags, x.tags);
        assert_eq!(m.details, x.details);
    }
}
