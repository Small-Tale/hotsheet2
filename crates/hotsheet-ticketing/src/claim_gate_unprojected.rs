//! HS2-92BV6R: notify a live local attempt whose merged projection has no holder.
//! This journal never edits claim history or grants backend/mutation authority.

use super::*;

const JOURNAL: &str = "hotsheet-unprojected-claim-notices.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Notice {
    attempt: Ulid,
    expires_at: Timestamp,
    conflict: ClaimConflict,
    acknowledged: bool,
}

fn read(path: &Path) -> Result<Vec<Notice>, StoreError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

/// Do not let another host's Release of the same worker id retire this host's attempt.
fn live_attempt<'a>(
    ticket: &'a Ticket,
    host: &str,
    now: &Timestamp,
) -> Option<(&'a ClaimEvent, &'a Timestamp)> {
    if ticket.claimed_by.is_some() {
        return None;
    }
    let start = ticket.claim_history.iter().rposition(|event| {
        event.kind == ClaimEventKind::Claim && event.host.as_deref() == Some(host)
    })?;
    let claim = &ticket.claim_history[start];
    let mut expiry = claim.lease_expires_at.as_ref();
    for event in ticket.claim_history[start + 1..]
        .iter()
        .filter(|event| event.worker == claim.worker && event.host.as_deref() == Some(host))
    {
        match event.kind {
            ClaimEventKind::Release => return None,
            ClaimEventKind::Renew if event.lease_expires_at.is_some() => {
                expiry = event.lease_expires_at.as_ref()
            }
            ClaimEventKind::Claim | ClaimEventKind::Renew => {}
        }
    }
    let expiry = expiry?;
    lease_live(Some(expiry.as_str()), now).then_some((claim, expiry))
}

pub(super) fn reconcile(store: &FsStore, now: &Timestamp) -> Result<Reconciled, StoreError> {
    let (Some(host), Some(path)) = (crate::claim_host::local_host_id(), git_path(store, JOURNAL))
    else {
        return Ok(Reconciled::default());
    };
    // The history contains the host even when all projected claim fields disappeared.
    // Escaped/quoted values remain candidates; parsing makes the authority decision.
    let listing = store.list_tickets_prefiltered(|fm| {
        fm.contains('\\') || (fm.contains(&host) && plain_value(fm, "claimed_by").is_none())
    })?;
    if listing.tickets.is_empty() && !path.exists() {
        return Ok(Reconciled {
            conflicts: Vec::new(),
            skipped: listing.corrupt,
        });
    }
    store.with_ticket_transaction(|| {
        let mut journal = read(&path)?;
        let mut changed = false;
        let mut conflicts = Vec::new();
        for candidate in listing.tickets {
            let ticket = store.read_ticket(&candidate.id)?;
            let Some((claim, expiry)) = live_attempt(&ticket, &host, now) else {
                continue;
            };
            if let Some(existing) = journal
                .iter_mut()
                .find(|notice| notice.conflict.ticket == ticket.id && notice.attempt == claim.id)
            {
                if existing.expires_at != *expiry {
                    existing.expires_at = expiry.clone();
                    changed = true;
                }
                continue;
            }
            let conflict = ClaimConflict {
                ticket: ticket.id,
                slug: ticket.slug.clone(),
                worker: claim.worker.clone(),
                holder: String::new(),
                holder_confirmed: Some(false),
                detected_at: now.clone(),
            };
            journal.push(Notice {
                attempt: claim.id,
                expires_at: expiry.clone(),
                conflict: conflict.clone(),
                acknowledged: false,
            });
            conflicts.push(conflict);
            changed = true;
        }
        let before = journal.len();
        // Keep unreachable notices even after expiry. Delivered receipts suppress repeated
        // sync notifications for the whole lease, including a subsequently observed renewal.
        journal.retain(|notice| {
            !notice.acknowledged || lease_live(Some(notice.expires_at.as_str()), now)
        });
        if changed || journal.len() != before {
            write_json(&path, &journal)?;
        }
        Ok(Reconciled {
            conflicts,
            skipped: listing.corrupt,
        })
    })
}

pub(super) fn pending(store: &FsStore) -> Vec<ClaimConflict> {
    let Some(path) = git_path(store, JOURNAL) else {
        return Vec::new();
    };
    match read(&path) {
        Ok(notices) => notices
            .into_iter()
            .filter(|notice| !notice.acknowledged)
            .map(|notice| notice.conflict)
            .collect(),
        Err(error) => {
            tracing::warn!(error = %error, "could not read unconfirmed claim notices");
            Vec::new()
        }
    }
}

pub(super) fn acknowledge(store: &FsStore, delivered: &[ClaimConflict]) -> Result<(), StoreError> {
    if delivered.is_empty() {
        return Ok(());
    }
    let Some(path) = git_path(store, JOURNAL) else {
        return Ok(());
    };
    store.with_ticket_transaction(|| {
        let mut journal = read(&path)?;
        let mut changed = false;
        for notice in &mut journal {
            if !notice.acknowledged && delivered.contains(&notice.conflict) {
                notice.acknowledged = true;
                changed = true;
            }
        }
        if changed {
            write_json(&path, &journal)?
        }
        Ok(())
    })
}

#[cfg(test)]
#[path = "claim_gate_unprojected_tests.rs"]
mod tests;
