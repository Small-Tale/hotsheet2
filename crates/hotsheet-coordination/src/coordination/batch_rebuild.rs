//! Rebuilding batch member state on a fresh clone from a carried ledger (HS2-Z24GMK).
//!
//! The maintainer chose "Carry the ledger": the integrator copies the old host's
//! `batches.json` to the new clone, and `coordination batch-replay --ledger <file>`
//! verifies every member against the receipts on the ticket remote. The caller reads the
//! receipts and passes the replay in ([`super::batch_replay::replay_verified_completions`]);
//! this module only applies it to the pool, under the pool lock, all or nothing:
//!
//! - the carried ledger is installed into a pool with no batches, or accepted unchanged
//!   when the pool already holds the same ledger; any other local ledger is refused;
//! - a member whose receipt completes it moves from `ci` to `done` when the pool holds its
//!   assignment, and is reported `absent` when it does not (a fresh clone);
//! - legacy, pending and superseded members keep their states;
//! - any refused member, including a local `done` member with no receipt, refuses the
//!   whole replay and nothing is written.
//!
//! Nothing here pushes code or writes a receipt, and a repeated replay changes nothing.

use serde::Serialize;

use super::batch::BatchLedger;
use super::batch_replay::{MemberCompletion, MemberReplay, RefusalKind};
use super::*;

/// What the replay did with the carried ledger file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerInstall {
    /// The pool had no batches; it now holds the carried ledger.
    Installed,
    /// The pool already held the same ledger.
    Unchanged,
    /// The carried ledger records no batch, so there was nothing to install.
    Empty,
}

/// One member after replay, with the local assignment's phase (`None`: the pool does not
/// hold the assignment, as on a fresh clone).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RebuiltMember {
    #[serde(flatten)]
    pub replay: MemberReplay,
    pub assignment_phase: Option<Phase>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BatchReplayReport {
    pub ledger: LedgerInstall,
    pub dry_run: bool,
    pub members: Vec<RebuiltMember>,
    /// Assignments this replay moved to `done`; empty on a repeat.
    pub moved: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum BatchReplayError {
    #[error(transparent)]
    Pool(#[from] CoordinationError),
    #[error(
        "the local batch ledger differs from the carried ledger; batch-replay installs a carried ledger only into a pool without batches or one that already holds the same ledger"
    )]
    Diverged,
    #[error("batch replay refused {}", describe(.0))]
    Refused(Vec<MemberReplay>),
}

impl BatchReplayError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Pool(error) => error.code(),
            Self::Diverged => "ledger_diverged",
            Self::Refused(_) => "replay_refused",
        }
    }
}

fn describe(refused: &[MemberReplay]) -> String {
    refused
        .iter()
        .map(|member| match &member.completion {
            MemberCompletion::Refused { kind, reason } => format!(
                "{} in batch {} ({}): {reason}",
                member.slug,
                member.batch,
                serde_json::to_value(kind)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default()
            ),
            _ => format!("{} in batch {}", member.slug, member.batch),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Whether a ledger holds nothing to install: no batch and no train departure.
fn empty(ledger: &BatchLedger) -> bool {
    ledger.batches.is_empty() && ledger.train_departures.is_empty()
}

/// Refuse a pending member the local pool already marks done: the receipt that would
/// justify it is missing. Every other replay passes through unchanged.
fn check_local(state: &State, replays: Vec<MemberReplay>) -> Vec<MemberReplay> {
    replays
        .into_iter()
        .map(|mut replay| {
            let done = state
                .assignments
                .get(&replay.assignment)
                .is_some_and(|a| a.phase == Phase::Done);
            if done && replay.completion == MemberCompletion::Pending {
                replay.completion = MemberCompletion::Refused {
                    kind: RefusalKind::MissingReceipt,
                    reason: format!(
                        "assignment {} is done in this pool, but no receipt records its completion",
                        replay.assignment
                    ),
                };
            }
            replay
        })
        .collect()
}

impl Coordinator {
    /// Apply a replay of `carried` (HS2-Z24GMK). `replays` must come from
    /// `replay_verified_completions` over the same ledger. A dry run reports what the
    /// replay would do and writes nothing.
    pub fn batch_replay(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        carried: BatchLedger,
        replays: Vec<MemberReplay>,
        dry_run: bool,
    ) -> Result<BatchReplayReport, BatchReplayError> {
        self.change_batches(|state, ledger| {
            Self::batch_integrator(state, integrator, generation, now)?;
            let replays = check_local(state, replays);
            let refused: Vec<_> = replays
                .iter()
                .filter(|r| matches!(r.completion, MemberCompletion::Refused { .. }))
                .cloned()
                .collect();
            if !refused.is_empty() {
                return Ok(Err(BatchReplayError::Refused(refused)));
            }
            let install = if empty(&carried) {
                LedgerInstall::Empty
            } else if *ledger == carried {
                LedgerInstall::Unchanged
            } else if empty(ledger) {
                LedgerInstall::Installed
            } else {
                return Ok(Err(BatchReplayError::Diverged));
            };
            let mut next_state = state.clone();
            let mut moved = Vec::new();
            for replay in &replays {
                if !matches!(replay.completion, MemberCompletion::Completed { .. }) {
                    continue;
                }
                let Some(assignment) = next_state.assignments.get(&replay.assignment) else {
                    continue;
                };
                if assignment.phase != Phase::Done {
                    Self::move_member(
                        &mut next_state,
                        integrator,
                        &replay.assignment,
                        Phase::Ci,
                        Phase::Done,
                    )?;
                    moved.push(replay.assignment.clone());
                }
            }
            let members = replays
                .into_iter()
                .map(|replay| RebuiltMember {
                    assignment_phase: next_state
                        .assignments
                        .get(&replay.assignment)
                        .map(|a| a.phase),
                    replay,
                })
                .collect();
            if !dry_run {
                *state = next_state;
                if install == LedgerInstall::Installed {
                    *ledger = carried;
                }
            }
            Ok(Ok(BatchReplayReport {
                ledger: install,
                dry_run,
                members,
                moved,
            }))
        })?
    }
}
