//! HS2-7JPG0A: keep ambiguous local claim projections from granting mutation authority.

use std::cmp::Ordering;
use std::collections::HashSet;

use hotsheet_model::{ClaimEvent, ClaimEventKind, Ticket, Timestamp};

use super::{OpError, claim_available};
use crate::claim_host;

pub(super) fn latest_claim(ticket: &Ticket) -> Option<&ClaimEvent> {
    ticket
        .claim_history
        .iter()
        .rev()
        .find(|event| event.kind == ClaimEventKind::Claim)
}

fn is_projected_origin(ticket: &Ticket, event: &ClaimEvent) -> bool {
    ticket.claimed_by.as_deref() == Some(event.worker.as_str())
        && event
            .host
            .as_ref()
            .is_none_or(|recorded| ticket.claim_host.as_ref() == Some(recorded))
}

pub(super) fn conflicted(ticket: &Ticket, now: &Timestamp) -> bool {
    // The projected lease may have been renewed from a diverged checkout after the last Claim
    // in the merged history. An expired competitor does not establish that older attempt's
    // authority. Stop extending the projection and allow a fresh Claim when the leases end.
    let projected_live = !claim_available(ticket, now);
    if projected_live
        && latest_claim(ticket).is_some_and(|event| !is_projected_origin(ticket, event))
    {
        return true;
    }

    // The projected expiry governs its own matching origin. Preserve any distinct live
    // origin, including when a merge cleared the entire projection. The latest transition
    // of each origin carries its final observed lease or release.
    let mut origins = HashSet::new();
    ticket
        .claim_history
        .iter()
        .enumerate()
        .rev()
        .any(|(index, event)| {
            !is_projected_origin(ticket, event)
                && origins.insert((event.worker.as_str(), event.host.as_deref()))
                && event.kind != ClaimEventKind::Release
                && event
                    .lease_expires_at
                    .as_ref()
                    .is_some_and(|expiry| expiry.chronological_cmp(now) == Some(Ordering::Greater))
                && !legacy_release_matches(ticket, index, event)
        })
}

// A legacy lease can have a hostless Claim followed by a known-host Renew or Release.
// A later Claim or multiple newer origins with the same worker break that inference.
fn legacy_release_matches(ticket: &Ticket, index: usize, event: &ClaimEvent) -> bool {
    if event.host.is_some() {
        return false;
    }
    let mut successor_host = None;
    for later in ticket.claim_history[index + 1..]
        .iter()
        .filter(|later| later.worker == event.worker)
    {
        let Some(host) = later.host.as_deref() else {
            return false;
        };
        if *successor_host.get_or_insert(host) != host {
            return false;
        }
        match later.kind {
            ClaimEventKind::Claim => return false,
            ClaimEventKind::Renew => {}
            ClaimEventKind::Release => return true,
        }
    }
    false
}

pub(super) fn validate_local(ticket: &Ticket, now: &Timestamp) -> Result<(), OpError> {
    let reason = if conflicted(ticket, now) {
        "conflicting claim history; wait for the leases to expire before taking a fresh claim"
    } else if !claim_available(ticket, now)
        && ticket
            .claim_host
            .as_deref()
            .is_some_and(|recorded| !claim_host::is_local_host(recorded))
    {
        "live claim belongs to a different host; use that host or wait for the lease to expire"
    } else {
        return Ok(());
    };
    Err(OpError::ClaimUnavailable {
        slug: ticket.slug.clone(),
        reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FsStore, merge_tickets, ops, store::StoreMetadata};
    use hotsheet_model::{StartedPhase, Status, Ulid};

    fn at(minutes: i64) -> Timestamp {
        Timestamp::from_datetime(
            time::OffsetDateTime::UNIX_EPOCH + time::Duration::minutes(minutes),
        )
    }

    fn event(
        kind: ClaimEventKind,
        worker: &str,
        host: &str,
        occurred: i64,
        expires: i64,
    ) -> ClaimEvent {
        ClaimEvent {
            id: Ulid::new(),
            kind,
            worker: worker.into(),
            at: at(occurred),
            lease_expires_at: Some(at(expires)),
            eta_at: None,
            worker_label: None,
            host: Some(host.into()),
            reason: None,
            holder: None,
        }
    }

    fn project(ticket: &mut Ticket, history: Vec<ClaimEvent>) {
        let last = history.last().unwrap();
        ticket.status = Status::Started;
        ticket.started_phase = Some(StartedPhase::InitialTesting);
        ticket.claimed_by = Some(last.worker.clone());
        ticket.claim_host = last.host.clone();
        ticket.claim_lease_expires_at = last.lease_expires_at.clone();
        ticket.updated_at = last.at.clone();
        ticket.claim_count = 1;
        ticket.claim_history = history;
    }

    fn is_conflict(error: &OpError) -> bool {
        matches!(error, OpError::ClaimUnavailable { reason, .. } if reason.starts_with("conflicting claim history"))
    }

    #[test]
    fn hs2_7jpg0a_merged_attempts_cannot_mutate_or_publish_until_safe_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let me = claim_host::local_host_id().unwrap();
        let base = Ticket::new(Ulid::new(), "HS-1", "Synthetic", "bug", at(0), at(0));
        for peer in ["different-worker", "worker"] {
            let first = event(ClaimEventKind::Claim, "worker", &me, 1, 21);
            let other = event(ClaimEventKind::Claim, peer, "synthetic-other-host", 2, 12);
            let renewal = event(ClaimEventKind::Renew, "worker", &me, 3, 30);
            let mut a = base.clone();
            project(&mut a, vec![first.clone(), renewal.clone()]);
            let mut b = base.clone();
            project(&mut b, vec![other.clone()]);
            for (ours, theirs) in [(&a, &b), (&b, &a)] {
                let merged = merge_tickets(&base, ours, theirs).ticket;
                assert_eq!(merged.claimed_by.as_deref(), Some("worker"));
                assert_eq!(merged.claim_host.as_deref(), Some(me.as_str()));
                assert_eq!(
                    merged.claim_history,
                    [first.clone(), other.clone(), renewal.clone()]
                );
                store.write_ticket_committing(&merged).unwrap();
                // The competitor's expiry alone cannot promote the projected older attempt.
                for now in [at(5), at(13)] {
                    assert!(is_conflict(
                        &ops::exact_live_claim_attempt(&store, &merged, "worker", &now)
                            .unwrap_err()
                    ));
                    assert!(is_conflict(
                        &ops::renew(&store, &merged.id, now.clone(), at(40), "worker").unwrap_err()
                    ));
                    assert!(is_conflict(
                        &ops::renew_live_attempt_with_clock(
                            &store,
                            &merged.id,
                            "worker",
                            &first.id,
                            || (now.clone(), at(40))
                        )
                        .unwrap_err()
                    ));
                    assert!(is_conflict(
                        &ops::claim(&store, &merged.id, &now, at(40), "worker", None).unwrap_err()
                    ));
                    assert!(is_conflict(
                        &ops::release(&store, &merged.id, now.clone(), "worker", false)
                            .unwrap_err()
                    ));
                    assert!(matches!(
                        ops::release_automatic(&store, &merged.id, now.clone(), "worker", first.id)
                            .unwrap(),
                        ops::AutomaticRelease::Unverified | ops::AutomaticRelease::Replaced
                    ));
                    assert!(
                        matches!(ops::publish_handoff_note(&store, &merged.id, ops::HandoffPublication {
                        note_id: Ulid::new(), now: now.clone(), worker: "worker", claim_attempt: &first.id,
                        reviewed_updated_at: &merged.updated_at, text: "Synthetic handoff".into(),
                    }), Err(OpError::StaleHandoff(reason)) if reason.starts_with("conflicting claim history"))
                    );
                    assert_eq!(store.read_ticket(&merged.id).unwrap(), merged);
                }
                let recovered =
                    ops::claim(&store, &merged.id, &at(30), at(60), "fresh", None).unwrap();
                assert_eq!(
                    &recovered.claim_history[..3],
                    merged.claim_history.as_slice()
                );
                assert_eq!(
                    ops::exact_live_claim_attempt(&store, &recovered, "fresh", &at(30)).unwrap(),
                    recovered.claim_history.last().map(|event| event.id)
                );
            }
        }
    }

    #[test]
    fn hs2_7jpg0a_automatic_and_exact_acquisition_wait_for_the_unprojected_live_lease() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let me = claim_host::local_host_id().unwrap();
        let mut ticket = Ticket::new(Ulid::new(), "HS-1", "Synthetic", "bug", at(0), at(0));
        let other = event(ClaimEventKind::Claim, "peer", "synthetic-other-host", 1, 30);
        let projected = event(ClaimEventKind::Claim, "old", &me, 2, 10);
        project(&mut ticket, vec![other, projected]);
        store.write_ticket_committing(&ticket).unwrap();
        assert!(ops::claim_available(&ticket, &at(11)));
        assert!(ops::peek_claim_next(&store, &at(11)).unwrap().is_none());
        assert!(
            ops::claim_next(&store, &at(11), at(50), "fresh", None)
                .unwrap()
                .is_none()
        );
        assert!(is_conflict(
            &ops::claim(&store, &ticket.id, &at(11), at(50), "fresh", None).unwrap_err()
        ));
        assert_eq!(store.read_ticket(&ticket.id).unwrap(), ticket);
        assert!(
            ops::claim_next(&store, &at(30), at(50), "fresh", None)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn hs2_7jpg0a_merged_release_does_not_hide_another_hosts_live_claim() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let me = claim_host::local_host_id().unwrap();
        let mut base = Ticket::new(Ulid::new(), "HS-1", "Synthetic", "bug", at(0), at(0));
        let original = event(ClaimEventKind::Claim, "original", &me, 1, 10);
        let original_attempt = original.id;
        project(&mut base, vec![original.clone()]);
        store.write_ticket_committing(&base).unwrap();
        let released = ops::release(&store, &base.id, at(13), "original", false).unwrap();
        let mut claimed = base.clone();
        let peer = event(
            ClaimEventKind::Claim,
            "peer",
            "synthetic-other-host",
            12,
            30,
        );
        project(&mut claimed, vec![original, peer]);
        for (ours, theirs) in [(&released, &claimed), (&claimed, &released)] {
            let merged = merge_tickets(&base, ours, theirs).ticket;
            assert!(merged.claimed_by.is_none());
            assert_eq!(merged.claim_history.len(), 3);
            store.write_ticket_committing(&merged).unwrap();
            assert!(ops::peek_claim_next(&store, &at(14)).unwrap().is_none());
            assert!(is_conflict(
                &ops::claim(&store, &merged.id, &at(14), at(60), "fresh", None).unwrap_err()
            ));
            assert!(is_conflict(
                &ops::release(&store, &merged.id, at(14), "original", false).unwrap_err()
            ));
            assert!(matches!(
                ops::release_automatic(&store, &merged.id, at(14), "original", original_attempt)
                    .unwrap(),
                ops::AutomaticRelease::Unverified
            ));
            assert!(matches!(
                ops::release_legacy_local_claim(&store, &merged, at(14)).unwrap(),
                ops::AutomaticRelease::Unverified
            ));
            assert_eq!(store.read_ticket(&merged.id).unwrap(), merged);
            assert!(matches!(
                ops::release_automatic(&store, &merged.id, at(30), "original", original_attempt)
                    .unwrap(),
                ops::AutomaticRelease::AlreadyClear
            ));
            assert!(ops::claim(&store, &merged.id, &at(30), at(60), "fresh", None).is_ok());
        }
    }

    #[test]
    fn hs2_7jpg0a_legacy_claim_is_not_a_cross_host_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let mut legacy = Ticket::new(Ulid::new(), "HS-1", "Legacy", "bug", at(0), at(0));
        legacy.status = Status::Started;
        legacy.claimed_by = Some("legacy".into());
        legacy.claim_lease_expires_at = Some(at(10));
        let mut historical = event(ClaimEventKind::Claim, "legacy", "unused", 0, 10);
        historical.host = None;
        legacy.claim_history.push(historical.clone());
        store.write_ticket_committing(&legacy).unwrap();
        assert_eq!(
            ops::exact_live_claim_attempt(&store, &legacy, "legacy", &at(1)).unwrap(),
            Some(historical.id)
        );
        assert!(
            ops::release(&store, &legacy.id, at(1), "legacy", false)
                .unwrap()
                .claimed_by
                .is_none()
        );
        assert!(ops::peek_claim_next(&store, &at(2)).unwrap().is_some());

        store.write_ticket_committing(&legacy).unwrap();
        ops::renew(&store, &legacy.id, at(1), at(20), "legacy").unwrap();
        let mut released = ops::release(&store, &legacy.id, at(2), "legacy", false).unwrap();
        assert!(ops::peek_claim_next(&store, &at(3)).unwrap().is_some());
        ops::claim(&store, &legacy.id, &at(3), at(20), "legacy", None).unwrap();
        ops::release(&store, &legacy.id, at(4), "legacy", false).unwrap();
        assert!(ops::peek_claim_next(&store, &at(5)).unwrap().is_some());

        let another = event(ClaimEventKind::Claim, "legacy", "other-host", 2, 4);
        let mut another_release = event(ClaimEventKind::Release, "legacy", "other-host", 3, 4);
        another_release.lease_expires_at = None;
        released.claim_history = vec![historical, another, another_release];
        assert!(conflicted(&released, &at(5)));

        legacy.claim_history.clear();
        store.write_ticket_committing(&legacy).unwrap();
        assert_eq!(
            ops::exact_live_claim_attempt(&store, &legacy, "legacy", &at(1)).unwrap(),
            None
        );
        let renewed = ops::renew(&store, &legacy.id, at(1), at(20), "legacy").unwrap();
        assert_eq!(renewed.claim_lease_expires_at, Some(at(20)));
        let released = ops::release(&store, &legacy.id, at(2), "legacy", false).unwrap();
        assert!(released.claimed_by.is_none());
    }

    #[test]
    fn hs2_7jpg0a_same_worker_on_another_host_cannot_adopt_a_live_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let mut ticket = Ticket::new(Ulid::new(), "HS-1", "Foreign", "bug", at(0), at(0));
        let foreign = event(
            ClaimEventKind::Claim,
            "worker",
            "synthetic-other-host",
            1,
            10,
        );
        project(&mut ticket, vec![foreign]);
        store.write_ticket_committing(&ticket).unwrap();
        assert!(matches!(
            ops::exact_live_claim_attempt(&store, &ticket, "worker", &at(3)),
            Err(OpError::ClaimUnavailable { reason, .. }) if reason.contains("different host")
        ));
        assert!(ops::renew(&store, &ticket.id, at(3), at(20), "worker").is_err());
        assert!(ops::release(&store, &ticket.id, at(3), "worker", false).is_err());
        assert_eq!(store.read_ticket(&ticket.id).unwrap(), ticket);
        assert!(ops::claim(&store, &ticket.id, &at(10), at(20), "worker", None).is_ok());
    }
}
