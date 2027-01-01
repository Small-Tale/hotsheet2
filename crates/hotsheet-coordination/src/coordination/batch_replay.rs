//! Replaying batch members' managed completions from receipts (HS2-Q0SN8S).
//!
//! The maintainer chose "Reserve at handoff": a worker admits each member's completion
//! reservation before releasing its claim, the ledger records the reservation's
//! `completion_operation`, and batch green (or staged promotion) finalizes it with the
//! serial protocol's one receipt per ticket. The local ledger is then only a projection:
//! a fresh clone, or a host the owner moved to, rebuilds each member's completion from the
//! durable receipts on the ticket remote, and never needs a second code push.
//!
//! Everything here is pure. The caller reads receipts through the managed completion store
//! and passes their facts in, so replay can be tested without Git and can never publish.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

pub use hotsheet_ticketing::managed_completion::ReceiptRefusal;

use super::batch::{BatchLedger, BatchManifest, BatchState, BatchTicket};

/// Why replay refused a member (HS2-Z24GMK), so callers branch on a type, not a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    /// The receipt names another operation, ticket or a commit outside the member's
    /// shipping commits.
    Mismatch,
    /// The ledger records the operation for more than one member or live batch.
    Duplicate,
    /// A receipt exists before the batch is green (unstaged) or promoted (staged).
    NotFinal,
    /// The receipt or a record it names fails verification.
    Tampered,
    /// The receipt exists but its reservation or an object it names is missing.
    Incomplete,
    /// The ticket remote could not confirm the receipt.
    Unreachable,
    /// The local pool marks the member done, but no receipt exists (HS2-Z24GMK).
    MissingReceipt,
}

impl From<ReceiptRefusal> for RefusalKind {
    fn from(refusal: ReceiptRefusal) -> Self {
        match refusal {
            ReceiptRefusal::Tampered => Self::Tampered,
            ReceiptRefusal::Incomplete => Self::Incomplete,
            ReceiptRefusal::Unreachable => Self::Unreachable,
        }
    }
}

/// The facts replay needs from one verified completion receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptFacts {
    /// The receipt's operation id.
    pub operation: String,
    /// The completed ticket's native id.
    pub ticket: String,
    /// The code commit the completion published.
    pub publication: String,
}

/// What a member's receipt says about its completion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MemberCompletion {
    /// The member records no completion intent: an older handoff, completed the legacy way.
    Legacy,
    /// The intent is recorded but no receipt exists yet: finalization is still owed.
    Pending,
    /// The receipt completes the member with this publication; nothing is pushed again.
    Completed { publication: String },
    /// The receipt or the ledger disagrees, so replay refuses to complete the member.
    Refused { kind: RefusalKind, reason: String },
    /// This batch gave the member back (aborted, re-staged or invalidated) and the live
    /// batch `by` took it again with the same operation (HS2-N0JAES). The member's
    /// completion is replayed there, never here.
    Superseded { by: String },
}

/// One member's replayed completion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MemberReplay {
    pub batch: String,
    pub assignment: String,
    pub slug: String,
    #[serde(flatten)]
    pub completion: MemberCompletion,
}

/// Whether the batch's code is where a completion may be finalized: an unstaged batch once
/// its covering CI run is green, a staged batch only once it is promoted to `main`.
pub fn finalizable(batch: &BatchManifest) -> bool {
    match batch.staging {
        None => batch.state == BatchState::Green,
        Some(_) => batch.state == BatchState::Promoted,
    }
}

/// Replay every member of every batch from its receipt. `receipt` looks up the verified
/// receipt for an operation id. Members appear in batch id, then integration, order.
///
/// An aborted, re-staged or invalidated batch returns its members to handoff with their
/// admissions (HS2-K3D6CP), so the batch that takes the same assignment next records the
/// same operation. The released entry is [`MemberCompletion::Superseded`] by that live
/// batch, and one no live batch holds yet replays as its own (pending, or refused for an
/// early receipt). An operation recorded for two different assignments or tickets, or by
/// two live batches, is refused for every member that records it (HS2-N0JAES).
pub fn replay_completions(
    ledger: &BatchLedger,
    receipt: impl Fn(&str) -> Option<ReceiptFacts>,
) -> Vec<MemberReplay> {
    replay_verified_completions(ledger, |operation| Ok(receipt(operation)))
}

/// [`replay_completions`] over receipts read from a remote that can refuse them
/// (HS2-Z24GMK): a tampered, incomplete or unconfirmed receipt refuses its member with
/// that [`RefusalKind`]. The result does not depend on the order of batches or members in
/// the carried file: batches replay in id order and every member's operation is checked
/// against every other entry that records it.
pub fn replay_verified_completions(
    ledger: &BatchLedger,
    receipt: impl Fn(&str) -> Result<Option<ReceiptFacts>, ReceiptRefusal>,
) -> Vec<MemberReplay> {
    let holders = operation_holders(ledger);
    let mut replays = Vec::new();
    for (id, batch) in &ledger.batches {
        for member in &batch.tickets {
            let completion = match member.completion_operation.as_deref() {
                None => MemberCompletion::Legacy,
                Some(operation) => {
                    let entries = &holders[operation];
                    let identities: BTreeSet<_> =
                        entries.iter().map(|h| (h.assignment, h.ticket)).collect();
                    let live: Vec<_> = entries.iter().filter(|h| h.live).collect();
                    if identities.len() > 1 || live.len() > 1 {
                        MemberCompletion::Refused {
                            kind: RefusalKind::Duplicate,
                            reason: format!(
                                "operation {operation} is recorded for more than one batch member"
                            ),
                        }
                    } else if let (true, [holder]) = (batch.state.released(), live.as_slice()) {
                        MemberCompletion::Superseded {
                            by: holder.batch.to_owned(),
                        }
                    } else {
                        replay_member(batch, member, operation, receipt(operation))
                    }
                }
            };
            replays.push(MemberReplay {
                batch: id.clone(),
                assignment: member.assignment.clone(),
                slug: member.slug.clone(),
                completion,
            });
        }
    }
    replays
}

/// One ledger entry that records an operation.
struct Holder<'l> {
    batch: &'l str,
    live: bool,
    assignment: &'l str,
    ticket: &'l str,
}

fn operation_holders(ledger: &BatchLedger) -> BTreeMap<&str, Vec<Holder<'_>>> {
    let mut holders: BTreeMap<&str, Vec<Holder<'_>>> = BTreeMap::new();
    for (id, batch) in &ledger.batches {
        for member in &batch.tickets {
            if let Some(operation) = member.completion_operation.as_deref() {
                holders.entry(operation).or_default().push(Holder {
                    batch: id,
                    live: !batch.state.released(),
                    assignment: &member.assignment,
                    ticket: &member.ticket.native_id,
                });
            }
        }
    }
    holders
}

fn replay_member(
    batch: &BatchManifest,
    member: &BatchTicket,
    operation: &str,
    receipt: Result<Option<ReceiptFacts>, ReceiptRefusal>,
) -> MemberCompletion {
    let refuse = |reason: String| MemberCompletion::Refused {
        kind: RefusalKind::Mismatch,
        reason,
    };
    let receipt = match receipt {
        Ok(Some(receipt)) => receipt,
        Ok(None) => return MemberCompletion::Pending,
        Err(refusal) => {
            return MemberCompletion::Refused {
                kind: refusal.into(),
                reason: format!("the receipt for {operation}: {refusal}"),
            };
        }
    };
    if receipt.operation != operation {
        return refuse(format!(
            "the receipt for {operation} names operation {}",
            receipt.operation
        ));
    }
    if receipt.ticket != member.ticket.native_id {
        return refuse(format!(
            "the receipt for {operation} completes ticket {}, not {}",
            receipt.ticket, member.ticket.native_id
        ));
    }
    if !member.shipping_commits.contains(&receipt.publication) {
        return refuse(format!(
            "the receipt for {operation} publishes {}, which is not among {}'s shipping commits",
            receipt.publication, member.slug
        ));
    }
    if !finalizable(batch) {
        // A receipt before green or promotion means the completion ran ahead of the
        // batch's verification; replay never confirms it (denied or pending promotion).
        return MemberCompletion::Refused {
            kind: RefusalKind::NotFinal,
            reason: format!(
                "batch {} is {}, so {}'s completion cannot be final yet",
                batch.id, batch.state, member.slug
            ),
        };
    }
    MemberCompletion::Completed {
        publication: receipt.publication,
    }
}

/// Refuse to act on a staged batch whose integration branch has moved past it to something
/// that does not contain it. The tip is current when it is this batch's staged commit or a
/// staged commit of a batch stacked above it; anything else is stale (HS2-Q0SN8S).
pub fn check_staging_tip(
    ledger: &BatchLedger,
    batch_id: &str,
    integration_tip: &str,
) -> Result<(), String> {
    let Some(batch) = ledger.batches.get(batch_id) else {
        return Err(format!("unknown batch {batch_id}"));
    };
    let Some(staging) = batch.staging.as_ref() else {
        return Err(format!("batch {batch_id} is not staged"));
    };
    let Some(staged) = staging.staged_commit.as_deref() else {
        return Err(format!("batch {batch_id} has no staged commit yet"));
    };
    if staged == integration_tip {
        return Ok(());
    }
    let stacked_above = ledger.batches.iter().any(|(id, other)| {
        id != batch_id
            && !other.state.released()
            && other
                .staging
                .as_ref()
                .is_some_and(|s| s.staged_commit.as_deref() == Some(integration_tip))
            && stacks_on(ledger, id, batch_id)
    });
    if stacked_above {
        Ok(())
    } else {
        Err(format!(
            "integration tip {integration_tip} is neither batch {batch_id}'s staged commit {staged} nor a batch stacked on it; refusing a stale staging tip"
        ))
    }
}

fn stacks_on(ledger: &BatchLedger, id: &str, ancestor: &str) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = ledger
        .batches
        .get(id)
        .and_then(|b| b.staging.as_ref()?.parent.clone());
    while let Some(parent) = next {
        if parent == ancestor {
            return true;
        }
        if !seen.insert(parent.clone()) {
            return false;
        }
        next = ledger
            .batches
            .get(&parent)
            .and_then(|b| b.staging.as_ref()?.parent.clone());
    }
    false
}
