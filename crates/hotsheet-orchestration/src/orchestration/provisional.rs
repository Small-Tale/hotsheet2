//! HS2-JSF985: provisional work across orchestration targets.
//!
//! A step at the `provisional` readiness level (§26.15) may be worked ahead of its
//! prerequisites' pending gates when the orchestration policy and every involved
//! target's own policy opt in. The decision is the pure rule in
//! `hotsheet_ticketing::orchestration::provisional_standings`, which applies the
//! single-project rule of HS2-2SJPCH. This module gathers what that rule reads, admits
//! a dispatch, and keeps the ledger of work that was started that way.
//!
//! The ledger is the single-project one, `SpeculationLedger`, with its own storage
//! (`orchestration-provisional.json`): `record`, `apply`, `rebase`, `reopen` and the
//! owed-note bookkeeping are reused as they are. Gate results reach it where every
//! gate change is published and where interrupted runs are reconciled; nothing here
//! runs on a timer or contacts a provider.
use std::collections::{BTreeMap, BTreeSet};

use hotsheet_model::NoteKind;
use hotsheet_ticketing::TicketRef;
use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::orchestration::{
    AuditOutcome, AuditRecord, DenialReason, Gate, GateFacts, GateFilter, GateKind, GateRegistry,
    GateState, PlanFacts, PlanStep, PolicyBody, Prerequisite, ProvisionalBasis,
    ProvisionalStanding, ProvisionalStore, ReadinessError, ReadinessLevel, RunEvent,
    RunEventJournal, RunEventKind, RunEventSource, RunTarget, RunTicket, SpeculationInputs,
    StepReadiness, TargetAction, TargetSpeculation, TicketKey, gate_observation,
    provisional_standings, summarize, ticket_key,
};
use hotsheet_ticketing::provisional::{GateObservation, GateResult, IntegrationRule};
use serde::{Deserialize, Serialize};

use super::milestone_speculation::MilestoneProof;
use super::*;
use crate::coordination::speculation::{
    PendingGate, QualifiedGateBasis, Rebase, Recovery, SpeculationEventKind, SpeculationLedger,
    SpeculationState, SpeculativeRecord,
};

#[path = "provisional_milestone_ledger.rs"]
mod milestone_ledger;
use milestone_ledger::{
    MilestoneCheck, MilestoneCheckState, require_milestone_recovery, set_milestone_unverified,
};

const MAX_REASON_BYTES: usize = 64;
/// HS2-NCMATS: the reason the orchestrator's own redo cancels a reopened run with.
pub(super) const REDO_REASON: &str = "reopened_redo";

/// What the ledger cannot hold about one record: which step and targets it is about.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkRecord {
    step_id: String,
    ticket: RunTicket,
    target: RunTarget,
    operation_id: String,
    recorded_at_ms: u64,
    bases: Vec<ProvisionalBasis>,
    /// HS2-VPD0ZV: an exact membership and plan witness also stands behind these gates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    milestone_proof: Option<MilestoneProof>,
    /// Once the admitted evidence changes, only explicit recovery can admit new work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    milestone_recovery_required: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    milestone_unverified: bool,
    #[serde(default)]
    milestone_check_revision: u64,
    /// A later confirmed dispatch explicitly admitted after this proof was reopened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    milestone_replacement_operation: Option<String>,
    /// A fresh proof took over, or a confirmed replacement finished.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    milestone_recovery_resolved: bool,
    /// Old evidence that cannot be matched to a unique qualified ticket.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    basis_review_required: bool,
    /// HS2-2K0DM8: the fix commit the working session was last told to rebase onto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    told_rebase: Option<String>,
    /// HS2-NCMATS: the orchestrator's own redo of this reopened work, under the
    /// `speculation.redo_reopened` switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    redo: Option<Redo>,
}

pub(super) struct AdmissionEvidence<'a> {
    pub(super) standing: &'a ProvisionalStanding,
    pub(super) milestone_proof: Option<&'a MilestoneProof>,
    pub(super) fresh_integration: Option<IntegrationRule>,
}

/// HS2-NCMATS: one redo of reopened work: the operation its permission is asked under,
/// and whether it is settled (the run was cancelled, or a person was asked instead).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Redo {
    operation_id: String,
    #[serde(default)]
    settled: bool,
}

/// A target's own speculation setting as its machine last reported it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetSeen {
    #[serde(default)]
    speculation: Option<TargetSpeculation>,
    at_ms: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(from = "StoredDocument")]
struct Document {
    #[serde(default)]
    ledger: SpeculationLedger,
    /// By the ledger's assignment key.
    #[serde(default)]
    work: BTreeMap<String, WorkRecord>,
    #[serde(default)]
    targets: BTreeMap<String, TargetSeen>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredDocument {
    #[serde(default)]
    ledger: SpeculationLedger,
    #[serde(default)]
    work: BTreeMap<String, WorkRecord>,
    #[serde(default)]
    targets: BTreeMap<String, TargetSeen>,
}

impl From<StoredDocument> for Document {
    fn from(stored: StoredDocument) -> Self {
        let StoredDocument {
            mut ledger,
            mut work,
            targets,
        } = stored;
        for (assignment, record) in &mut ledger.records {
            let Some(work) = work.get_mut(assignment) else {
                continue;
            };
            // Legacy ledgers have native ids and commits. Their companion work may
            // identify the exact gate, but only when the mapping is unambiguous.
            let complete = !work.basis_review_required && record.gates.len() == work.bases.len();
            let mut recheck = false;
            for gate in &mut record.gates {
                let unqualified = gate.qualified_basis.is_none();
                gate.red_needs_verification |= unqualified && gate.result == GateResult::Red;
                let legacy_green = record.state != SpeculationState::Reopened
                    && unqualified
                    && gate.result == GateResult::Green;
                gate.qualified_basis = complete
                    .then(|| basis_for_gate(work, gate))
                    .flatten()
                    .map(qualified_basis);
                // The old SHA-wide reconciler could copy a green verdict to
                // another ticket even when only one saved basis remains.
                if legacy_green && gate.qualified_basis.is_some() {
                    gate.result = GateResult::Unknown;
                    gate.run = None;
                    recheck = true;
                }
            }
            let matched: BTreeSet<_> = record
                .gates
                .iter()
                .filter_map(|gate| Some((gate.qualified_basis.clone()?, gate.commit.clone())))
                .collect();
            if needs_basis_review(record)
                || work
                    .bases
                    .iter()
                    .any(|basis| !matched.contains(&(qualified_basis(basis), basis.commit.clone())))
            {
                work.basis_review_required = true;
                for gate in &mut record.gates {
                    gate.qualified_basis = None;
                }
            }
            if record.state != SpeculationState::Reopened
                && (work.basis_review_required
                    || record.gates.iter().any(|gate| gate.red_needs_verification))
            {
                record.state = SpeculationState::AtRisk;
            } else if recheck && record.state == SpeculationState::Confirmed {
                record.state = SpeculationState::Provisional;
            }
        }
        Self {
            ledger,
            work,
            targets,
        }
    }
}

impl Document {
    fn current_work(&self) -> BTreeMap<&str, (&SpeculativeRecord, &WorkRecord)> {
        let mut current = BTreeMap::new();
        for (assignment, work) in &self.work {
            let Some(record) = self.ledger.records.get(assignment) else {
                continue;
            };
            let newest = current
                .entry(work.step_id.as_str())
                .or_insert((record, work));
            if assignment_order(record, work) > assignment_order(newest.0, newest.1) {
                *newest = (record, work);
            }
        }
        current
    }

    fn watched_bases(&self) -> BTreeSet<(QualifiedGateBasis, String)> {
        self.ledger
            .records
            .values()
            .filter(|record| live(record.state) && !needs_basis_review(record))
            .flat_map(|record| {
                let milestone = self.work.get(&record.assignment).is_some_and(|work| {
                    work.milestone_proof.is_some() && !work.milestone_recovery_required
                });
                record
                    .gates
                    .iter()
                    .filter(move |gate| milestone || gate.result != GateResult::Green)
            })
            .filter_map(|gate| Some((gate.qualified_basis.clone()?, gate.commit.clone())))
            .collect()
    }
}

/// HS2-J3SMMT: the ledger keeps at most `MAX_LEDGER_RECORDS`, forgetting the oldest
/// confirmed and settled reopened work first. A dependent milestone recovery keeps
/// its active hold. A forgotten record's work entry goes with it.
impl hotsheet_ticketing::orchestration::Retiring for Document {
    fn retire(&mut self) -> bool {
        use crate::coordination::speculation::MAX_LEDGER_RECORDS;
        if self.ledger.records.len() <= MAX_LEDGER_RECORDS {
            return false;
        }
        let protected: BTreeSet<_> = self
            .current_work()
            .into_values()
            .filter(|(record, work)| awaiting_milestone_replacement(record, work))
            .map(|(record, _)| record.assignment.clone())
            .collect();
        let retired = if protected.is_empty() {
            self.ledger.retire_settled(MAX_LEDGER_RECORDS)
        } else {
            self.ledger
                .retire_settled_except(MAX_LEDGER_RECORDS, |id| protected.contains(id))
        };
        for key in &retired {
            self.work.remove(key);
        }
        !retired.is_empty()
    }
}

/// One gate provisional work rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProvisionalGate {
    /// The prerequisite ticket the gate belongs to.
    pub target_id: String,
    pub connection_id: String,
    pub native_id: String,
    pub commit: String,
    /// The standing CI gates of that commit when the work was recorded or rebased.
    pub gate_ids: Vec<String>,
    pub result: GateResult,
    /// The gate, or the provider run of a verdict. Never output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

/// One piece of work that was started ahead of a pending gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProvisionalWork {
    pub assignment: String,
    pub step_id: String,
    /// The orchestration ticket the work is for.
    pub ticket: RunTicket,
    /// The target ticket being worked.
    pub target: RunTarget,
    pub operation_id: String,
    pub state: SpeculationState,
    pub depth: u32,
    /// `provisional on <ticket> CI <gate>` for each undecided gate, or the state.
    pub explain: String,
    pub gates: Vec<ProvisionalGate>,
    /// The saved gate evidence can't be assigned to exact prerequisites.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub basis_review_required: bool,
    /// How at-risk work recovers once the failing prerequisite is repaired.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Recovery>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reopen_reason: Option<String>,
    pub recorded_at_ms: u64,
    /// HS2-ERYQDV: the working target project's own integration rule when the work
    /// was recorded.
    pub integration: IntegrationRule,
    /// The work must stay off the target's shipping branch while a parked assignment,
    /// an unresolved evidence change, a risk or a reopen holds it.
    pub held: bool,
}

/// A prerequisite whose gate failed under provisional work: its repair comes first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepairFirst {
    pub target_id: String,
    pub connection_id: String,
    pub native_id: String,
    pub commit: String,
    /// The steps whose provisional work stands on the failed gate.
    pub stacked: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProvisionalView {
    /// False while the orchestration policy does not opt in.
    pub enabled: bool,
    /// Unconfirmed work first.
    pub work: Vec<ProvisionalWork>,
    pub repair_first: Vec<RepairFirst>,
    /// Gates that were superseded, cancelled or lost under provisional work.
    pub reevaluate: Vec<ProvisionalGate>,
}

/// `readiness reopen`: the fix of a failed prerequisite invalidated this work.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReopenProvisional {
    pub step_id: String,
    /// A stable code, never free text.
    pub reason: String,
}

/// Per step id: the rule's answer for a provisional step, and the recorded work.
pub(super) type Annotations = (
    BTreeMap<String, ProvisionalStanding>,
    BTreeMap<String, ProvisionalWork>,
);

struct Audited<'a> {
    action: &'a str,
    outcome: AuditOutcome,
    reason: &'a str,
    operation_id: Option<&'a str>,
}

/// One state change to publish.
struct Change {
    step_id: String,
    reason: &'static str,
    gate_id: Option<String>,
    dedupe: String,
}

fn seconds(now_ms: u64) -> i64 {
    i64::try_from(now_ms / 1000).unwrap_or(i64::MAX)
}

fn refused() -> OrchestrationError {
    OrchestrationError::Invalid("the provisional ledger refused the change")
}

fn qualified_basis(basis: &ProvisionalBasis) -> QualifiedGateBasis {
    QualifiedGateBasis {
        target_id: basis.target_id.clone(),
        connection_id: basis.connection_id.clone(),
        native_id: basis.native_id.clone(),
        pinned: basis.pinned,
    }
}

fn basis_matches(basis: &ProvisionalBasis, scope: &QualifiedGateBasis) -> bool {
    basis.target_id == scope.target_id
        && basis.connection_id == scope.connection_id
        && basis.native_id == scope.native_id
        && basis.pinned == scope.pinned
}

fn basis_for_gate<'a>(work: &'a WorkRecord, gate: &PendingGate) -> Option<&'a ProvisionalBasis> {
    let mut matches = work.bases.iter().filter(|basis| {
        basis.commit == gate.commit
            && basis.native_id == gate.blocker
            && gate
                .qualified_basis
                .as_ref()
                .is_none_or(|scope| basis_matches(basis, scope))
    });
    let first = matches.next()?;
    matches.all(|other| other == first).then_some(first)
}

fn needs_basis_review(record: &SpeculativeRecord) -> bool {
    record.gates.is_empty()
        || record
            .gates
            .iter()
            .any(|gate| gate.qualified_basis.is_none())
}

fn view_gates(record: &SpeculativeRecord, work: &WorkRecord) -> Vec<ProvisionalGate> {
    record
        .gates
        .iter()
        .map(|gate| {
            let basis = gate
                .qualified_basis
                .as_ref()
                .and_then(|_| basis_for_gate(work, gate));
            let verified = basis.is_some() && !gate.red_needs_verification;
            ProvisionalGate {
                target_id: basis.map(|b| b.target_id.clone()).unwrap_or_default(),
                connection_id: basis.map(|b| b.connection_id.clone()).unwrap_or_default(),
                native_id: gate.blocker.clone(),
                commit: gate.commit.clone(),
                gate_ids: basis.map(|b| b.gate_ids.clone()).unwrap_or_default(),
                result: if verified {
                    if work.milestone_proof.is_some()
                        && basis.is_some_and(|read| read.gate == GateResult::Green)
                    {
                        GateResult::Green
                    } else {
                        gate.result
                    }
                } else {
                    GateResult::Unknown
                },
                run: if verified { gate.run.clone() } else { None },
            }
        })
        .collect()
}

fn view_work(record: &SpeculativeRecord, work: &WorkRecord) -> ProvisionalWork {
    let basis_review_required = work.basis_review_required
        || (record.gates.iter().any(|gate| gate.red_needs_verification)
            && !record.gates.iter().any(PendingGate::verified_red));
    let gates = view_gates(record, work);
    let explain = if live(record.state) && basis_review_required {
        "The original qualified gate basis is ambiguous. Reopen this work after reviewing its prerequisites."
            .into()
    } else if live(record.state) && work.milestone_recovery_required {
        "Milestone evidence changed. Review the prerequisites and reopen this work.".into()
    } else if live(record.state) && work.milestone_unverified {
        "Milestone evidence could not be verified. The assignment is held until a fresh read."
            .into()
    } else if record.state == SpeculationState::Provisional
        && work.milestone_proof.is_some()
        && !gates.is_empty()
        && gates.iter().all(|gate| gate.result == GateResult::Green)
    {
        "CI passed. Waiting for milestone confirmation.".into()
    } else {
        record.explain()
    };
    ProvisionalWork {
        assignment: record.assignment.clone(),
        step_id: work.step_id.clone(),
        ticket: work.ticket.clone(),
        target: work.target.clone(),
        operation_id: work.operation_id.clone(),
        state: record.state,
        depth: record.depth,
        explain,
        gates,
        basis_review_required,
        recovery: (record.state == SpeculationState::AtRisk && !basis_review_required)
            .then(|| {
                record.risks.iter().rev().find_map(|risk| {
                    let scope = risk.qualified_basis.as_ref()?;
                    record
                        .gates
                        .iter()
                        .any(|gate| {
                            gate.verified_red()
                                && gate.commit == risk.gate_commit
                                && gate.qualified_basis.as_ref() == Some(scope)
                        })
                        .then_some(risk.recovery)
                })
            })
            .flatten(),
        reopen_reason: record.reopen_reason.clone(),
        recorded_at_ms: work.recorded_at_ms,
        integration: record.integration,
        held: match record.state {
            SpeculationState::Confirmed => false,
            SpeculationState::AtRisk => true,
            SpeculationState::Reopened => {
                work.milestone_proof.is_none() || !work.milestone_recovery_resolved
            }
            SpeculationState::Provisional => {
                work.milestone_recovery_required
                    || work.milestone_unverified
                    || record.integration == IntegrationRule::Parked
            }
        },
    }
}

fn live(state: SpeculationState) -> bool {
    matches!(
        state,
        SpeculationState::Provisional | SpeculationState::AtRisk
    )
}

fn assignment_number(assignment: &str, step_id: &str) -> Option<usize> {
    assignment
        .strip_prefix(step_id)?
        .strip_prefix('-')?
        .parse()
        .ok()
}

fn assignment_order(record: &SpeculativeRecord, work: &WorkRecord) -> (bool, Option<usize>, u64) {
    (
        live(record.state),
        assignment_number(&record.assignment, &work.step_id),
        work.recorded_at_ms,
    )
}

fn awaiting_milestone_replacement(record: &SpeculativeRecord, work: &WorkRecord) -> bool {
    record.state == SpeculationState::Reopened
        && work.milestone_proof.is_some()
        && !work.milestone_recovery_resolved
}

/// The newest record of a step: the live one when there is one.
fn of_step<'a>(
    document: &'a Document,
    step_id: &str,
) -> Option<(&'a SpeculativeRecord, &'a WorkRecord)> {
    document
        .work
        .iter()
        .filter(|(_, work)| work.step_id == step_id)
        .filter_map(|(assignment, work)| Some((document.ledger.records.get(assignment)?, work)))
        .max_by_key(|(record, work)| assignment_order(record, work))
}

/// The provider run a verdict rests on, as an identifier the ledger accepts; the
/// gate's own id otherwise.
fn run_name(gates: &[Gate], state: GateState) -> Option<String> {
    let gate = gates
        .iter()
        .find(|gate| gate.state == state)
        .or(gates.first())?;
    let named = gate
        .evidence
        .as_ref()
        .filter(|_| matches!(state, GateState::Failed | GateState::Passed))
        .map(|evidence| format!("{}.{}", evidence.reference, evidence.attempt))
        .filter(|name| {
            name.len() <= 128
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
        });
    Some(named.unwrap_or_else(|| gate.gate_id.clone()))
}

/// One transition of one record as an event; `dedupe` is the record's own history
/// length, so the same transition is published once however often it is found.
fn event(
    ledger: &SpeculationLedger,
    work: &BTreeMap<String, WorkRecord>,
    assignment: &str,
    reason: &'static str,
    gate_id: Option<String>,
) -> Option<Change> {
    let record = ledger.records.get(assignment)?;
    Some(Change {
        step_id: work.get(assignment)?.step_id.clone(),
        reason,
        gate_id,
        dedupe: format!("provisional-{assignment}-{}", record.events.len()),
    })
}

impl OrchestrationRuntime {
    fn provisional_store(&self) -> ProvisionalStore {
        ProvisionalStore::new(&self.home)
    }

    /// The policy, when it opts in to provisional work anywhere. `None` is the
    /// default, under which nothing in this module is read, computed or written. A
    /// policy that cannot be read opts in to nothing: reads that never depended on
    /// the policy keep answering, and the gate denies every action anyway (§26.8).
    pub(super) fn speculating(&self, owner_id: &str) -> Option<PolicyBody> {
        self.policy(owner_id)
            .ok()
            .and_then(|view| view.policy)
            .filter(PolicyBody::speculates)
    }

    /// The tag whose presence on a target ticket opts it out, while the policy opts
    /// in to provisional work. `None` otherwise: tags are then not read at all.
    pub(super) fn opt_out_tag(&self, owner_id: &str) -> Option<String> {
        self.speculating(owner_id)
            .map(|policy| policy.speculation.opt_out_tag)
    }

    fn provisional_audit(
        &self,
        owner_id: &str,
        target_id: &str,
        actor: Option<&MutationActor>,
        entry: Audited<'_>,
        tx: &mut Transaction<'_>,
    ) -> Result<(), OrchestrationError> {
        self.audit_record(
            owner_id,
            AuditRecord {
                at_ms: tx.clock.now_ms(),
                actor_role: access::role_code(actor),
                actor_id: actor.and_then(|actor| actor.id.clone()),
                target_id: Some(target_id.into()),
                action: entry.action.into(),
                operation_id: entry.operation_id.map(Into::into),
                outcome: entry.outcome,
                reason: Some(entry.reason.into()),
                permission_id: None,
                requested_by: None,
            },
        )
    }

    fn provisional_publish(&self, owner_id: &str, changes: Vec<Change>, now_ms: u64) {
        if changes.is_empty() {
            return;
        }
        let Some(journal) = best_effort(
            "provisional_journal_open",
            Some(owner_id),
            None,
            RunEventJournal::new(&self.home, owner_id),
        ) else {
            return;
        };
        for change in changes {
            let event = RunEvent {
                at_ms: now_ms,
                // Like a readiness event: the step may have no run yet.
                run_id: None,
                step_id: Some(change.step_id),
                kind: RunEventKind::Provisional,
                source: RunEventSource::Orchestrator,
                state: None,
                reason: Some(change.reason.into()),
                actor_id: None,
                dedupe: Some(change.dedupe),
                gate_id: change.gate_id,
                gate_state: None,
            };
            Self::record_run_event_with(owner_id, event, |event| journal.record(event));
        }
    }

    fn provisional_note(
        &self,
        owner_id: &str,
        ticket: &RunTicket,
        text: String,
        tx: &mut Transaction<'_>,
    ) -> bool {
        let ticket = OrchestrationTicket {
            connection_id: ticket.connection_id.clone(),
            native_id: ticket.native_id.clone(),
        };
        self.record_best_effort_ticket_note(
            owner_id,
            &ticket,
            "provisional_activity",
            NoteKind::Activity,
            text,
            tx,
        )
    }

    /// HS2-2K0DM8: reopened work whose run is still active is a judgment call: whether
    /// to stop that run, keep it or hand it off is a person's decision, so the
    /// orchestrator asks on the orchestration ticket with a `FEEDBACK NEEDED` note and
    /// acts on nothing. The answer is given with the run's own controls; once the run
    /// is cancelled and the prerequisites are confirmed, the step is dispatched again
    /// from confirmed state, as any ready step is.
    fn provisional_reopen_decision(
        &self,
        owner_id: &str,
        ticket: &RunTicket,
        step_id: &str,
        operation_id: &str,
        tx: &mut Transaction<'_>,
    ) {
        let runs = self.run_list(owner_id, false).unwrap_or_default();
        let Some(run) = self.provisional_live_run(owner_id, &runs, step_id, operation_id) else {
            return;
        };
        let orchestration = OrchestrationTicket {
            connection_id: ticket.connection_id.clone(),
            native_id: ticket.native_id.clone(),
        };
        let text = format!(
            "FEEDBACK NEEDED: provisional work of plan step `{step}` (operation `{operation}`) \
             was reopened, and its run `{run}` on target `{target}` is still active.\n\n\
             CHOICE: What should happen to that run?\n\
             - **Cancel it and redo the step (recommended).** `hotsheet-cli orchestration run \
             cancel {run} --project {owner_id}`. Once its prerequisites are confirmed, \
             dispatch the step again (`run dispatch`); that start is a new record on \
             confirmed state.\n\
             - **Hand it off.** `hotsheet-cli orchestration run handoff {run} --project \
             {owner_id}`: a person takes the work over on the target.\n\
             - **Keep it.** Nothing more is done; the work continues on the reopened base.",
            step = step_id,
            operation = operation_id,
            run = run.run_id,
            target = run.target.target_id,
        );
        self.record_best_effort_ticket_note(
            owner_id,
            &orchestration,
            "provisional_reopened",
            NoteKind::Regular,
            text,
            tx,
        );
    }

    /// HS2-NCMATS: whether the policy lets the orchestrator redo reopened work itself.
    fn redo_reopened(&self, owner_id: &str) -> bool {
        self.policy(owner_id)
            .ok()
            .and_then(|view| view.policy)
            .is_some_and(|policy| policy.speculation.redo_reopened)
    }

    /// HS2-NCMATS: with `speculation.redo_reopened` on, reopened work whose run is still
    /// active is redone by the orchestrator: it cancels the run itself, as an AI cancel,
    /// which does not hold the step, so the scheduler dispatches the step again once its
    /// prerequisites are confirmed. The cancel needs the permission a replacement start
    /// needs: `session_start` for the tool of the orchestrator-owned session working the
    /// run, or `work_start` when no such session works it. The existing permission card
    /// and remembered rules answer it, under one operation id per reopen. While a person
    /// has not answered, nothing is done and the next reconciliation asks again (an
    /// answer wakes the scheduler, whose pass reconciles). A denial, or a policy that
    /// refuses the start, falls back to the `FEEDBACK NEEDED` ask of HS2-2K0DM8, once.
    /// With the switch off, nothing here acts.
    fn provisional_redo_reopened(&self, owner_id: &str, tx: &mut Transaction<'_>) {
        if !self.redo_reopened(owner_id) {
            return;
        }
        let Ok(Some(document)) = self.provisional_store().read::<Document>(owner_id) else {
            return;
        };
        let owed: Vec<(String, WorkRecord, String)> = document
            .work
            .iter()
            .filter_map(|(assignment, work)| {
                let record = document.ledger.records.get(assignment)?;
                if record.state != SpeculationState::Reopened
                    || work.redo.as_ref().is_some_and(|redo| redo.settled)
                {
                    return None;
                }
                let operation = work.redo.as_ref().map_or_else(
                    || format!("redo-{assignment}-{}", record.events.len()),
                    |redo| redo.operation_id.clone(),
                );
                Some((assignment.clone(), work.clone(), operation))
            })
            .collect();
        if owed.is_empty() {
            return;
        }
        let runs = self.run_list(owner_id, false).unwrap_or_default();
        let sessions = self.session_list(owner_id, true).unwrap_or_default();
        for (assignment, work, operation_id) in owed {
            let Some(run) =
                self.provisional_live_run(owner_id, &runs, &work.step_id, &work.operation_id)
            else {
                // The run ended: nothing to redo, and nobody to ask.
                self.provisional_redo_settle(owner_id, &assignment, &operation_id, true);
                continue;
            };
            let session = sessions.iter().find(|session| {
                session.run_id.as_deref() == Some(run.run_id.as_str())
                    && session.owner != hotsheet_ticketing::orchestration::SessionOwner::Human
            });
            let actor = run
                .history
                .first()
                .and_then(|entry| entry.actor_id.clone())
                .and_then(|id| MutationActor::parse("ai", Some(id)).ok());
            let request = match session {
                Some(session) => {
                    // HS2-DBCN9N: a start is checked against the policy's caps with the
                    // load it would run under; the replacement takes the slot of the
                    // session it replaces, so that one is not counted. Without a load
                    // the policy refuses the start, and the person is asked instead.
                    let load = self
                        .session_load(
                            owner_id,
                            &run.target.target_id,
                            &session.tool,
                            session.account.as_deref(),
                        )
                        .ok()
                        .map(|mut load| {
                            load.target_sessions = load.target_sessions.saturating_sub(1);
                            load.machine_sessions = load.machine_sessions.saturating_sub(1);
                            load.tool_sessions = load.tool_sessions.saturating_sub(1);
                            if load.account.is_some() {
                                load.account_sessions = load.account_sessions.saturating_sub(1);
                            }
                            load
                        });
                    let running = load.as_ref().map_or(0, |load| load.target_sessions);
                    ActionRequest {
                        session: Some(Self::session_request(session, true, running)),
                        load,
                        ..ActionRequest::new(TargetAction::SessionsManage)
                            .operation(operation_id.clone())
                    }
                }
                None => ActionRequest::new(TargetAction::WorkStart).operation(operation_id.clone()),
            };
            let answer = Self::target_ref(owner_id, &run.target.target_id)
                .and_then(|target| self.authorize(&target, actor.as_ref(), request, tx));
            match answer {
                Ok(_) => {
                    if self
                        .run_cancel_as(owner_id, &run.run_id, REDO_REASON, actor.as_ref(), tx)
                        .is_ok()
                    {
                        self.provisional_redo_settle(owner_id, &assignment, &operation_id, true);
                        self.provisional_note(
                            owner_id,
                            &work.ticket,
                            format!(
                                "Reopened provisional work of plan step `{}` is redone: its run \
                                 `{}` was cancelled (`{REDO_REASON}`, operation `{operation_id}`), \
                                 and the step is dispatched again once its prerequisites are \
                                 confirmed.",
                                work.step_id, run.run_id
                            ),
                            tx,
                        );
                    } else {
                        self.provisional_redo_settle(owner_id, &assignment, &operation_id, false);
                    }
                }
                // A person has not answered yet: the permission card asks.
                Err(OrchestrationError::PermissionRequired { .. }) => {
                    self.provisional_redo_settle(owner_id, &assignment, &operation_id, false);
                }
                Err(_) => {
                    self.provisional_redo_settle(owner_id, &assignment, &operation_id, true);
                    self.provisional_reopen_decision(
                        owner_id,
                        &work.ticket,
                        &work.step_id,
                        &work.operation_id,
                        tx,
                    );
                }
            }
        }
    }

    /// Record a redo's operation, and whether it is settled.
    fn provisional_redo_settle(
        &self,
        owner_id: &str,
        assignment: &str,
        operation_id: &str,
        settled: bool,
    ) {
        let _ = self
            .provisional_store()
            .update::<Document, _>(owner_id, |document| {
                let redo = Redo {
                    operation_id: operation_id.into(),
                    settled,
                };
                let changed = document.work.get_mut(assignment).is_some_and(|work| {
                    let fresh = work.redo.as_ref() != Some(&redo);
                    work.redo = Some(redo);
                    fresh
                });
                Ok(((), changed))
            });
    }

    /// HS2-2K0DM8: tell the session working at-risk work, still on its branch, that its
    /// failed base gate was repaired: rebase onto the fix. Each fix commit is told once
    /// per piece of work; a tell that cannot be delivered is tried again by the next
    /// reconciliation.
    fn provisional_tell_rebase(&self, owner_id: &str, tx: &mut Transaction<'_>) {
        let Ok(Some(document)) = self.provisional_store().read::<Document>(owner_id) else {
            return;
        };
        let owed: Vec<(String, String, String, String)> = document
            .work
            .iter()
            .filter_map(|(assignment, work)| {
                let record = document.ledger.records.get(assignment)?;
                if !live(record.state)
                    || needs_basis_review(record)
                    || record.gates.iter().any(|gate| gate.red_needs_verification)
                {
                    return None;
                }
                let fix = record
                    .events
                    .iter()
                    .rev()
                    .find(|event| event.kind == SpeculationEventKind::Rebased)?
                    .gate_commit
                    .clone()?;
                // Work already on its target's shipping branch is re-verified by the
                // next covering run; only work on its branch is rebased.
                let on_branch = record
                    .risks
                    .last()
                    .is_none_or(|risk| risk.recovery == Recovery::RebaseOntoFix);
                (on_branch && work.told_rebase.as_deref() != Some(fix.as_str())).then(|| {
                    (
                        assignment.clone(),
                        work.step_id.clone(),
                        work.operation_id.clone(),
                        fix,
                    )
                })
            })
            .collect();
        if owed.is_empty() {
            return;
        }
        let runs = self.run_list(owner_id, false).unwrap_or_default();
        let sessions = self.session_list(owner_id, true).unwrap_or_default();
        for (assignment, step_id, operation_id, fix) in owed {
            let Some(run) = self.provisional_live_run(owner_id, &runs, &step_id, &operation_id)
            else {
                continue;
            };
            let Some(session) = sessions.iter().find(|session| {
                session.run_id.as_deref() == Some(run.run_id.as_str())
                    && session.state == hotsheet_ticketing::orchestration::SessionState::Running
                    && session.owner != hotsheet_ticketing::orchestration::SessionOwner::Human
            }) else {
                continue;
            };
            let actor = super::watch::supervisor(run);
            if self
                .session_tell_rebase(owner_id, &session.session_id, &fix, actor.as_ref(), tx)
                .is_ok()
            {
                let _ = self
                    .provisional_store()
                    .update::<Document, _>(owner_id, |document| {
                        let changed = document.work.get_mut(&assignment).is_some_and(|work| {
                            let fresh = work.told_rebase.as_deref() != Some(fix.as_str());
                            work.told_rebase = Some(fix.clone());
                            fresh
                        });
                        Ok(((), changed))
                    });
            }
        }
    }

    /// HS2-PEFETT: the active run working a step's provisional work. A later dispatch
    /// of the step (the scheduler's `<id>.<n>`, or a person's own dispatch) keeps the
    /// live record and its first start's operation, which the milestone fence checks
    /// (§26.22), so the run is found by step: the run under the recorded operation
    /// while it is active, else the newest active run whose target ticket the plan
    /// maps to the step, as the dispatch guard maps it.
    fn provisional_live_run<'r>(
        &self,
        owner_id: &str,
        runs: &'r [hotsheet_ticketing::orchestration::Run],
        step_id: &str,
        operation_id: &str,
    ) -> Option<&'r hotsheet_ticketing::orchestration::Run> {
        let active = || runs.iter().filter(|run| !run.state.is_terminal());
        active()
            .find(|run| run.operation_id == operation_id)
            .or_else(|| {
                active()
                    .filter(|run| {
                        self.plan()
                            .find_target(owner_id, &run.target)
                            .ok()
                            .flatten()
                            .is_some_and(|step| step.step_id == step_id)
                    })
                    .max_by_key(|run| run.created_at_ms)
            })
    }

    /// HS2-ERYQDV: whether a step's live provisional work is under a `parked` rule.
    fn provisional_parked(&self, owner_id: &str, step_id: &str) -> bool {
        self.provisional_store()
            .read::<Document>(owner_id)
            .ok()
            .flatten()
            .and_then(|document| of_step(&document, step_id).map(|(record, _)| record.integration))
            == Some(IntegrationRule::Parked)
    }

    // ---- What the rule reads ----

    /// Record what each target's machine said of its own speculation setting. True
    /// when a stored setting changed.
    pub(super) fn provisional_targets_seen(
        &self,
        owner_id: &str,
        seen: &[(String, Option<TargetSpeculation>)],
        now_ms: u64,
    ) -> Result<bool, OrchestrationError> {
        if seen.is_empty() {
            return Ok(false);
        }
        self.provisional_store()
            .update::<Document, _>(owner_id, |document| {
                let mut changed = false;
                for (target_id, speculation) in seen {
                    let known = document.targets.get(target_id);
                    if known.is_none_or(|known| known.speculation != *speculation) {
                        document.targets.insert(
                            target_id.clone(),
                            TargetSeen {
                                speculation: *speculation,
                                at_ms: now_ms,
                            },
                        );
                        changed = true;
                    }
                }
                Ok((changed, changed))
            })
    }

    /// Ask each target's machine for its project's own speculation setting, through
    /// the gate as `gates_observe`. A target that answers without one has not opted
    /// in; a target that cannot be read is recorded as unknown. The rule refuses
    /// both, each with its own code.
    pub(super) fn provisional_targets_read(
        &self,
        owner_id: &str,
        target_ids: &BTreeSet<String>,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<(), OrchestrationError> {
        let seen: Vec<(String, Option<TargetSpeculation>)> = target_ids
            .iter()
            .map(|target_id| {
                let speculation = Self::target_ref(owner_id, target_id)
                    .and_then(|target| self.target_speculation(&target, actor, tx))
                    .ok();
                (target_id.clone(), speculation)
            })
            .collect();
        self.provisional_targets_seen(owner_id, &seen, tx.clock.now_ms())
            .map(|_| ())
    }

    /// HS2-FJ6MDW: a target project's own speculation setting, read alone through the
    /// gate as `gates_observe`: no capacity sample is taken. An older host without the
    /// read answers from its capacity snapshot, as before.
    pub fn target_speculation(
        &self,
        target: &TargetRef,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<TargetSpeculation, OrchestrationError> {
        let authorized = self.authorize(
            target,
            actor,
            ActionRequest::new(TargetAction::GatesObserve),
            tx,
        )?;
        let outcome = Self::destination(&authorized).and_then(|destination| {
            serde_json::from_value::<super::watch::HostedSpeculation>(self.hosted_call_at(
                destination,
                "/target-speculation",
                "GET",
                "",
                None,
                tx,
            )?)
            .map_err(|_| OrchestrationError::Observation(TargetFailure::InvalidResponse))
        });
        self.finish(target, &authorized, &outcome, tx)?;
        match outcome {
            Ok(hosted) => Ok(hosted.setting()),
            Err(OrchestrationError::TargetOperation(
                hotsheet_ticketing::orchestration::TargetOpError::PeerUnsupported,
            )) => self
                .target_capacity(target, &[], actor, tx)
                .map(|snapshot| {
                    snapshot
                        .speculation
                        .unwrap_or(TargetSpeculation::NOT_OPTED_IN)
                }),
            Err(error) => Err(error),
        }
    }

    /// The targets a step's provisional standing depends on: its own and those of its
    /// ticket prerequisites.
    pub(super) fn provisional_targets_of(step: &PlanStep) -> BTreeSet<String> {
        step.prerequisites
            .iter()
            .filter_map(Prerequisite::ticket_key)
            .map(|key| key.0)
            .chain([step.target.target_id.clone()])
            .collect()
    }

    /// The rule's answer per provisional step and the recorded work per step, for the
    /// readiness views. Both are empty while the policy does not opt in and nothing
    /// was ever recorded.
    pub(super) fn provisional_annotations(
        &self,
        owner_id: &str,
        answers: &[StepReadiness],
        facts: &PlanFacts,
    ) -> Result<Annotations, OrchestrationError> {
        let policy = self.speculating(owner_id);
        let document = self.provisional_store().read::<Document>(owner_id)?;
        let standings = match &policy {
            None => BTreeMap::new(),
            Some(policy) => {
                let targets: BTreeMap<String, TargetSpeculation> = document
                    .iter()
                    .flat_map(|document| &document.targets)
                    .filter_map(|(id, seen)| Some((id.clone(), seen.speculation?)))
                    .collect();
                provisional_standings(
                    answers,
                    facts,
                    &SpeculationInputs {
                        policy,
                        targets: &targets,
                    },
                )
            }
        };
        let mut work = BTreeMap::new();
        if let Some(document) = &document {
            for answer in answers {
                if let Some((record, recorded)) = of_step(document, &answer.step.step_id) {
                    work.insert(answer.step.step_id.clone(), view_work(record, recorded));
                }
            }
        }
        Ok((standings, work))
    }

    // ---- Admitting and recording ----

    /// Record that a step's work was started ahead of the gates in `standing`. A step
    /// with live provisional work keeps that record; nothing is recorded for a step
    /// that rests on no pending gate.
    pub(super) fn provisional_record(
        &self,
        owner_id: &str,
        step: &PlanStep,
        evidence: AdmissionEvidence<'_>,
        operation_id: &str,
        actor_id: &str,
        now_ms: u64,
    ) -> Result<Option<String>, OrchestrationError> {
        let AdmissionEvidence {
            standing,
            milestone_proof,
            fresh_integration,
        } = evidence;
        let Some(first) = standing.bases.first() else {
            return Ok(None);
        };
        let (assignment, created) =
            self.provisional_store()
                .update::<Document, _>(owner_id, |document| {
                    if let Some((record, _)) = of_step(document, &step.step_id)
                        && live(record.state)
                    {
                        if let Some(proof) = milestone_proof
                            && !document.work.get(&record.assignment).is_some_and(|work| {
                                !work.milestone_recovery_required
                                    && work.operation_id == operation_id
                                    && work.milestone_proof.as_ref() == Some(proof)
                            })
                        {
                            return Err(OrchestrationError::Readiness(
                                ReadinessError::ProvisionalRefused,
                            ));
                        }
                        return Ok(((record.assignment.clone(), false), false));
                    }
                    let superseded = of_step(document, &step.step_id)
                        .filter(|(record, work)| awaiting_milestone_replacement(record, work))
                        .map(|(record, _)| record.assignment.clone());
                    if superseded.is_some() && milestone_proof.is_none() {
                        return Err(OrchestrationError::Readiness(
                            ReadinessError::ProvisionalRefused,
                        ));
                    }
                    let attempt = document
                        .work
                        .iter()
                        .filter(|(_, work)| work.step_id == step.step_id)
                        .filter_map(|(id, _)| assignment_number(id, &step.step_id))
                        .max()
                        .unwrap_or_default()
                        .checked_add(1)
                        .ok_or(OrchestrationError::Corrupt)?;
                    let assignment = format!("{}-{attempt}", step.step_id);
                    // HS2-ERYQDV: the working project's own rule, as its machine last
                    // reported it.
                    let integration = fresh_integration
                        .or_else(|| {
                            document
                                .targets
                                .get(&step.target.target_id)
                                .and_then(|seen| seen.speculation)
                                .map(|setting| setting.integration)
                        })
                        .unwrap_or_default();
                    document
                        .ledger
                        .record(
                            SpeculativeRecord {
                                assignment: assignment.clone(),
                                ticket: TicketRef {
                                    connection_id: step.target.connection_id.clone(),
                                    native_id: step.target.native_id.clone(),
                                },
                                slug: step.step_id.clone(),
                                worker: actor_id.into(),
                                // Across targets the base is the prerequisite's
                                // integrated commit the work assumes, not a branch point.
                                base: first.commit.clone(),
                                depth: standing.depth,
                                integration,
                                gates: standing
                                    .bases
                                    .iter()
                                    .map(|basis| PendingGate {
                                        blocker: basis.native_id.clone(),
                                        slug: basis.native_id.clone(),
                                        commit: basis.commit.clone(),
                                        result: basis.gate,
                                        run: basis.gate_ids.first().cloned(),
                                        qualified_basis: Some(qualified_basis(basis)),
                                        red_needs_verification: false,
                                    })
                                    .collect(),
                                state: SpeculationState::Provisional,
                                risks: Vec::new(),
                                reopen_reason: None,
                                events: Vec::new(),
                            },
                            seconds(now_ms),
                        )
                        .map_err(|_| refused())?;
                    document.work.insert(
                        assignment.clone(),
                        WorkRecord {
                            step_id: step.step_id.clone(),
                            ticket: step.ticket.clone(),
                            target: step.target.clone(),
                            operation_id: operation_id.into(),
                            recorded_at_ms: now_ms,
                            bases: standing.bases.clone(),
                            milestone_proof: milestone_proof.cloned(),
                            milestone_recovery_required: false,
                            milestone_unverified: false,
                            milestone_check_revision: 0,
                            milestone_replacement_operation: None,
                            milestone_recovery_resolved: false,
                            basis_review_required: false,
                            told_rebase: None,
                            redo: None,
                        },
                    );
                    if let Some(previous) = superseded {
                        document
                            .work
                            .get_mut(&previous)
                            .ok_or(OrchestrationError::Corrupt)?
                            .milestone_recovery_resolved = true;
                    }
                    Ok(((assignment, true), true))
                })?;
        if created {
            self.provisional_publish(
                owner_id,
                vec![Change {
                    step_id: step.step_id.clone(),
                    reason: "provisional",
                    gate_id: first.gate_ids.first().cloned(),
                    dedupe: format!("provisional-{assignment}-1"),
                }],
                now_ms,
            );
        }
        Ok(Some(assignment))
    }

    /// The provisional half of the dispatch guard. Without the policy's opt-in for
    /// the step's target this is exactly the refusal it always was. With it, the
    /// involved targets' own settings are read fresh, the rule decides, a person is
    /// asked through a `provisional_dispatch` permission request unless it is their
    /// own act or a remembered rule allows it (HS2-XHQ1EH), and admitted work is
    /// recorded with the gates it rests on. `Ok(Some(id))` names the Allow Once
    /// answer to use once the run is recorded.
    pub(super) fn provisional_admit(
        &self,
        owner_id: &str,
        step: &PlanStep,
        dispatch: &super::readiness::GuardedDispatch<'_>,
        authorized: &Authorized,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<Option<String>, OrchestrationError> {
        let operation_id = dispatch.operation_id;
        let target_id = step.target.target_id.clone();
        let Some(policy) = self
            .speculating(owner_id)
            .filter(|policy| policy.speculation_allowed(&target_id))
        else {
            return Err(OrchestrationError::Readiness(ReadinessError::Provisional));
        };
        self.provisional_targets_read(owner_id, &Self::provisional_targets_of(step), actor, tx)?;
        // The tickets the step names are read again before anything is built on them:
        // their tags decide the opt-out (a plan defined before the opt-in never read
        // them), and a prerequisite that moved on since is judged as it stands now.
        self.readiness_refresh(
            owner_id,
            &RefreshReadiness {
                step_id: Some(step.step_id.clone()),
            },
            actor,
            tx,
        )?;
        let view = self.readiness(owner_id, &step.step_id, tx)?;
        if view.readiness.level != ReadinessLevel::Provisional {
            if dispatch.work_focus_settings_unavailable {
                return Err(OrchestrationError::Readiness(
                    ReadinessError::OutsideFocusedMilestones,
                ));
            }
            return match view.readiness.level.refusal() {
                None => Ok(None),
                Some(refusal) => Err(OrchestrationError::Readiness(refusal)),
            };
        }
        let milestone = self.milestone_standing(owner_id, step, &policy, actor, tx)?;
        let standing = milestone
            .as_ref()
            .map(|witness| &witness.standing)
            .or(view.speculation.as_ref())
            .ok_or(OrchestrationError::Readiness(ReadinessError::Provisional))?;
        let audit = |outcome, reason: &str, tx: &mut Transaction<'_>| {
            self.provisional_audit(
                owner_id,
                &target_id,
                actor,
                Audited {
                    action: "provisional_dispatch",
                    outcome,
                    reason,
                    operation_id: Some(operation_id),
                },
                tx,
            )
        };
        if !standing.allowed {
            audit(
                AuditOutcome::Denied,
                standing.refusal.as_deref().unwrap_or("speculation_refused"),
                tx,
            )?;
            return Err(OrchestrationError::Readiness(
                ReadinessError::ProvisionalRefused,
            ));
        }
        // An unavailable work focus cannot authorize an admission, even if a
        // concurrent settings repair produced a newer speculation observation.
        if dispatch.work_focus_settings_unavailable {
            return Err(OrchestrationError::Readiness(
                ReadinessError::OutsideFocusedMilestones,
            ));
        }
        let reference = Self::target_ref(owner_id, &target_id)?;
        let permission = match self.permission_gate(
            &reference,
            actor,
            &ActionRequest {
                provisional: true,
                ..ActionRequest::new(TargetAction::WorkStart).operation(operation_id)
            },
            tx,
        ) {
            Ok(permission) => permission,
            Err(OrchestrationError::Denied(DenialReason::PermissionDenied)) => {
                audit(AuditOutcome::Denied, "permission_denied", tx)?;
                return Err(OrchestrationError::Readiness(
                    ReadinessError::ProvisionalRefused,
                ));
            }
            Err(error) => {
                audit(AuditOutcome::Denied, error.code(), tx)?;
                return Err(error);
            }
        };
        audit(AuditOutcome::Allowed, "provisional", tx)?;
        let recorded = self.provisional_record(
            owner_id,
            step,
            AdmissionEvidence {
                standing,
                milestone_proof: milestone.as_ref().map(|witness| &witness.proof),
                fresh_integration: milestone.as_ref().and_then(|witness| witness.integration),
            },
            operation_id,
            &authorized.actor_id,
            tx.clock.now_ms(),
        )?;
        if recorded.is_some() {
            // Best effort, like a run's own note; the audit entry above is the record.
            let gates: Vec<String> = standing
                .bases
                .iter()
                .map(|basis| {
                    format!(
                        "gate `{}` of commit `{}`",
                        basis.gate_ids.first().map_or("unknown", String::as_str),
                        basis.commit
                    )
                })
                .collect();
            self.provisional_note(
                owner_id,
                &step.ticket,
                format!(
                    "Provisional dispatch: plan step `{}` is dispatched under operation \
                     `{operation_id}` ahead of {} (depth {} of {}).{}",
                    step.step_id,
                    gates.join(", "),
                    standing.depth,
                    standing.max_depth,
                    // HS2-ERYQDV: the working project's own rule travels with the work.
                    if self.provisional_parked(owner_id, &step.step_id) {
                        " Integration is parked: keep the work off the target's shipping \
                         branch until its base gates are green."
                    } else {
                        ""
                    },
                ),
                tx,
            );
        }
        Ok(permission)
    }

    // ---- Gate results ----

    /// Bring the ledger in line with this machine's gate records: a green gate
    /// confirms the work on it, a red one marks it at risk and names the run, a gate
    /// replaced by a newer link rebases it onto the replacement, and a superseded,
    /// cancelled or lost gate is listed for re-evaluation. Every change is one
    /// `provisional` run event and every at-risk mark one note on the orchestration
    /// ticket. Applying the same records again changes nothing, so it runs wherever a
    /// gate change is published and wherever an interruption is reconciled, and a
    /// result that arrived while the orchestrator was down is applied exactly once.
    /// Returns how many records changed.
    pub fn provisional_reconcile(
        &self,
        owner_id: &str,
        tx: &mut Transaction<'_>,
    ) -> Result<usize, OrchestrationError> {
        self.reconcile_milestone_replacements(owner_id, tx.clock.now_ms())?;
        let checks = self.check_provisional_milestones(owner_id, None, false, tx)?;
        let count = self.provisional_apply(owner_id, tx.clock.now_ms(), &checks)?;
        self.provisional_notes(owner_id, tx)?;
        // HS2-2K0DM8: sessions on at-risk work learn of the fix.
        self.provisional_tell_rebase(owner_id, tx);
        // HS2-NCMATS: reopened work is redone where the policy allows it.
        self.provisional_redo_reopened(owner_id, tx);
        Ok(count)
    }

    /// The ledger half of [`Self::provisional_reconcile`], for the one place a gate
    /// change is published, which has no transaction to write a note with. A note it
    /// leaves owed is written by the operation that caused the change.
    pub(super) fn provisional_gate_changed(&self, owner_id: &str, now_ms: u64) {
        let _ = self.provisional_apply(owner_id, now_ms, &BTreeMap::new());
    }

    fn provisional_apply(
        &self,
        owner_id: &str,
        now_ms: u64,
        milestone_checks: &BTreeMap<String, MilestoneCheck>,
    ) -> Result<usize, OrchestrationError> {
        let store = self.provisional_store();
        let Some(document) = store.read::<Document>(owner_id)? else {
            return Ok(0);
        };
        if document.watched_bases().is_empty() && milestone_checks.is_empty() {
            return Ok(0);
        }
        let gates: Vec<Gate> = GateRegistry::new(&self.home)
            .list(owner_id, &GateFilter::default())?
            .into_iter()
            .filter(|gate| gate.kind == GateKind::Ci)
            .collect();
        // Work whose own run already links a CI gate has reached its target's
        // shipping branch: the next covering run re-verifies it.
        let runs = self.runs().list(owner_id, false)?;
        let sites = self.project_sites(owner_id)?;
        let landed: BTreeSet<TicketKey> = runs
            .iter()
            .filter(|run| {
                gates
                    .iter()
                    .any(|gate| gate.run_id == run.run_id && gate.state != GateState::Superseded)
            })
            .map(|run| ticket_key(&run.target))
            .collect();
        let changes = store.update::<Document, _>(owner_id, |document| {
            let mut changes: Vec<Change> = Vec::new();
            let watched = document.watched_bases();
            let Document { ledger, work, .. } = document;
            for (assignment, check) in milestone_checks {
                if let Some(recorded) = work.get_mut(assignment)
                    && check.matches(recorded)
                    && !recorded.milestone_recovery_required
                    && ledger
                        .records
                        .get(assignment)
                        .is_some_and(|record| live(record.state))
                {
                    if check.state == MilestoneCheckState::Changed {
                        changes.extend(require_milestone_recovery(assignment, recorded));
                    } else {
                        changes.extend(set_milestone_unverified(
                            assignment,
                            recorded,
                            check.state == MilestoneCheckState::Unverified,
                        ));
                    }
                }
            }
            for (basis, commit) in watched {
                let target = RunTarget {
                    target_id: basis.target_id.clone(),
                    connection_id: basis.connection_id.clone(),
                    native_id: basis.native_id.clone(),
                };
                let matching_runs: BTreeMap<&str, _> = runs
                    .iter()
                    .filter(|run| sites.same_ticket(&run.target, &target))
                    .map(|run| (run.run_id.as_str(), run))
                    .collect();
                let standing_of = |keep: &dyn Fn(&Gate) -> bool| -> Vec<Gate> {
                    gates
                        .iter()
                        .filter(|gate| {
                            gate.state != GateState::Superseded
                                && sites.same_project(&gate.target_id, &basis.target_id)
                                && keep(gate)
                        })
                        .cloned()
                        .collect()
                };
                // What §26.15 reads for this prerequisite now: the standing gates of
                // the latest run on its ticket, unless the prerequisite pins a commit.
                let latest = (!basis.pinned)
                    .then(|| {
                        matching_runs
                            .values()
                            .copied()
                            .max_by_key(|run| (run.created_at_ms, &run.run_id))
                    })
                    .flatten();
                let current = latest.map_or_else(Vec::new, |run| {
                    standing_of(&|gate| gate.run_id == run.run_id)
                });
                let mut commits: Vec<&String> = current.iter().map(|gate| &gate.commit).collect();
                commits.sort();
                commits.dedup();
                if let [next] = commits.as_slice()
                    && **next != commit
                {
                    // The prerequisite's gate now stands for another commit: the fix.
                    let next = (*next).clone();
                    let summary = summarize(current.clone());
                    let (_, mut reading) = gate_observation(&GateFacts::from(&summary));
                    reading.run = run_name(&current, summary.ci);
                    let dependents: Vec<String> = ledger
                        .records
                        .values()
                        .filter(|record| {
                            live(record.state)
                                && record.gates.iter().any(|gate| {
                                    gate.commit == commit
                                        && gate.qualified_basis.as_ref() == Some(&basis)
                                        && gate.result != GateResult::Green
                                })
                        })
                        .map(|record| record.assignment.clone())
                        .collect();
                    for assignment in dependents {
                        if let Some(recorded) = work.get_mut(&assignment)
                            && recorded.milestone_proof.is_some()
                        {
                            changes.extend(require_milestone_recovery(&assignment, recorded));
                            continue;
                        }
                        let done = work
                            .get(&assignment)
                            .is_some_and(|recorded| landed.contains(&ticket_key(&recorded.target)));
                        // A replacement that is itself red is repaired first; the
                        // work stays at risk on the gate it knows.
                        let Ok(record) = ledger.rebase_qualified(
                            &assignment,
                            &Rebase {
                                replaces: commit.clone(),
                                gate_commit: next.clone(),
                                gate: reading.clone(),
                                base: Some(next.clone()),
                            },
                            &basis,
                            done,
                            seconds(now_ms),
                        ) else {
                            continue;
                        };
                        if let Some(recorded) = work.get_mut(&assignment) {
                            for recorded_basis in &mut recorded.bases {
                                if recorded_basis.commit == commit
                                    && basis_matches(recorded_basis, &basis)
                                {
                                    recorded_basis.commit = next.clone();
                                    recorded_basis.gate_ids =
                                        current.iter().map(|gate| gate.gate_id.clone()).collect();
                                    recorded_basis.gate = reading.result;
                                }
                            }
                        }
                        changes.extend(event(
                            ledger,
                            work,
                            &assignment,
                            if record.state == SpeculationState::Confirmed {
                                "confirmed"
                            } else {
                                "rebased"
                            },
                            current.first().map(|gate| gate.gate_id.clone()),
                        ));
                    }
                    continue;
                }
                let on_commit = |gate: &Gate| {
                    sites.same_project(&gate.target_id, &basis.target_id)
                        && matching_runs.contains_key(gate.run_id.as_str())
                        && gate.commit == commit
                };
                let standing = if basis.pinned {
                    standing_of(&on_commit)
                } else {
                    current
                        .into_iter()
                        .filter(|gate| gate.commit == commit)
                        .collect()
                };
                let (reading, reason_for, gate_id) = if standing.is_empty() {
                    let Some(old) = gates
                        .iter()
                        .find(|gate| on_commit(gate) && gate.state == GateState::Superseded)
                    else {
                        // This qualified prerequisite has no standing evidence.
                        continue;
                    };
                    // Superseded with nothing in its place: the branch moved.
                    (
                        GateObservation::of(GateResult::Superseded),
                        None,
                        Some(old.gate_id.clone()),
                    )
                } else {
                    let summary = summarize(standing.clone());
                    let (_, mut reading) = gate_observation(&GateFacts::from(&summary));
                    reading.run = run_name(&standing, summary.ci);
                    (
                        reading,
                        Some(()),
                        standing.first().map(|gate| gate.gate_id.clone()),
                    )
                };
                let gate_ids: Vec<_> = standing.iter().map(|gate| gate.gate_id.clone()).collect();
                for (assignment, recorded) in work.iter_mut() {
                    if recorded.milestone_proof.is_some()
                        && ledger
                            .records
                            .get(assignment)
                            .is_some_and(|record| live(record.state))
                        && recorded.bases.iter().any(|known| {
                            known.commit == commit
                                && basis_matches(known, &basis)
                                && !gate_ids.is_empty()
                                && (known.gate_ids.len() != gate_ids.len()
                                    || gate_ids.iter().any(|id| !known.gate_ids.contains(id)))
                        })
                    {
                        changes.extend(require_milestone_recovery(assignment, recorded));
                    }
                }
                // A verified CI result is visible even while the ledger waits on a
                // fresh membership check to confirm the assignment.
                if reading.result == GateResult::Green && !gate_ids.is_empty() {
                    for (assignment, recorded) in work.iter_mut() {
                        if recorded.milestone_proof.is_some()
                            && !recorded.milestone_recovery_required
                            && ledger
                                .records
                                .get(assignment)
                                .is_some_and(|record| live(record.state))
                            && !milestone_checks.get(assignment).is_some_and(|check| {
                                check.state == MilestoneCheckState::Confirmed
                                    && check.matches(recorded)
                            })
                            && let Some(base) = recorded.bases.iter_mut().find(|base| {
                                base.commit == commit
                                    && basis_matches(base, &basis)
                                    && base.gate != GateResult::Green
                            })
                        {
                            base.gate = GateResult::Green;
                            changes.push(Change {
                                step_id: recorded.step_id.clone(),
                                reason: "provisional",
                                gate_id: gate_id.clone(),
                                dedupe: format!(
                                    "provisional-{assignment}-milestone-gate-{}-{now_ms}",
                                    gate_id.as_deref().unwrap_or(&commit)
                                ),
                            });
                        }
                    }
                }
                let integrated = |assignment: &str| {
                    work.get(assignment)
                        .is_some_and(|recorded| landed.contains(&ticket_key(&recorded.target)))
                };
                let applies = |assignment: &str| {
                    let Some(recorded) = work.get(assignment) else {
                        return true;
                    };
                    if recorded.milestone_proof.is_none() {
                        return true;
                    }
                    !recorded.milestone_recovery_required
                        && (reading.result != GateResult::Green
                            || milestone_checks.get(assignment).is_some_and(|check| {
                                check.state == MilestoneCheckState::Confirmed
                                    && check.matches(recorded)
                            }))
                };
                for change in ledger
                    .apply_qualified(
                        &commit,
                        &basis,
                        &reading,
                        seconds(now_ms),
                        &integrated,
                        &applies,
                    )
                    .map_err(|_| refused())?
                {
                    if !standing.is_empty()
                        && let Some(recorded) = work.get_mut(&change.assignment)
                    {
                        for recorded_basis in &mut recorded.bases {
                            if recorded_basis.commit == commit
                                && basis_matches(recorded_basis, &basis)
                            {
                                recorded_basis.gate_ids =
                                    standing.iter().map(|gate| gate.gate_id.clone()).collect();
                                recorded_basis.gate = reading.result;
                            }
                        }
                    }
                    let reason = match (reason_for, change.to, change.result) {
                        (Some(()), SpeculationState::Confirmed, _) => "confirmed",
                        (Some(()), SpeculationState::AtRisk, _) => "at_risk",
                        (Some(()), _, GateResult::Pending) => "provisional",
                        _ => "reevaluate",
                    };
                    changes.extend(event(
                        ledger,
                        work,
                        &change.assignment,
                        reason,
                        gate_id.clone(),
                    ));
                }
            }
            let changed = !changes.is_empty();
            Ok((changes, changed))
        })?;
        let count = changes.len();
        self.provisional_publish(owner_id, changes, now_ms);
        if count != 0 && !milestone_checks.is_empty() {
            self.readiness_reevaluate(owner_id, now_ms);
        }
        Ok(count)
    }

    /// Write the at-risk notes the ledger still owes, each once. The ledger's lock is
    /// held from finding a note owed to marking it written, so two reconciliations at
    /// once (a gate follower and a request) write it once. A note that could not be
    /// written stays owed and is written by the next reconciliation.
    fn provisional_notes(
        &self,
        owner_id: &str,
        tx: &mut Transaction<'_>,
    ) -> Result<(), OrchestrationError> {
        let store = self.provisional_store();
        if store
            .read::<Document>(owner_id)?
            .is_none_or(|document| document.ledger.owed_notes().is_empty())
        {
            return Ok(());
        }
        store.update::<Document, _>(owner_id, |document| {
            let mut changed = false;
            for owed in document.ledger.owed_notes() {
                let Some(work) = document.work.get(&owed.assignment) else {
                    continue;
                };
                let Some(scope) = owed.qualified_basis.as_ref() else {
                    continue;
                };
                if work.basis_review_required {
                    continue;
                }
                let basis = work
                    .bases
                    .iter()
                    .find(|basis| basis.commit == owed.gate_commit && basis_matches(basis, scope));
                let text = format!(
                    "Provisional work at risk: plan step `{}` (operation `{}`) rests on commit \
                     `{}` of target ticket `{}` in target `{}`, whose CI run `{}` failed (gate \
                     `{}`). Recovery: {}.",
                    work.step_id,
                    work.operation_id,
                    owed.gate_commit,
                    scope.native_id,
                    scope.target_id,
                    owed.run,
                    basis
                        .and_then(|basis| basis.gate_ids.first())
                        .map_or("unknown", String::as_str),
                    match owed.recovery {
                        Recovery::RebaseOntoFix => "rebase onto the fix and rerun its gates",
                        Recovery::ReverifyByCoveringRun => {
                            "the next covering CI run of its own target re-verifies it"
                        }
                    },
                );
                let ticket = work.ticket.clone();
                if self.provisional_note(owner_id, &ticket, text, tx) {
                    document.ledger.noted_matching(
                        &owed.assignment,
                        &owed.gate_commit,
                        &owed.run,
                        Some(scope),
                    );
                    changed = true;
                }
            }
            Ok(((), changed))
        })
    }

    /// Best effort, for the places a consequence must not fail its cause.
    pub(super) fn provisional_follow(&self, owner_id: &str, tx: &mut Transaction<'_>) {
        let _ = self.provisional_reconcile(owner_id, tx);
    }

    // ---- Views ----

    /// At-risk provisional work per failed prerequisite ticket: the steps stacked on
    /// each. The scheduler raises that ticket's repair by them (§26.17).
    pub(super) fn provisional_stacked(
        &self,
        owner_id: &str,
    ) -> Result<BTreeMap<TicketKey, BTreeSet<String>>, OrchestrationError> {
        let mut stacked: BTreeMap<TicketKey, BTreeSet<String>> = BTreeMap::new();
        let Some(document) = self.provisional_store().read::<Document>(owner_id)? else {
            return Ok(stacked);
        };
        for (assignment, record) in &document.ledger.records {
            let Some(work) = document.work.get(assignment) else {
                continue;
            };
            if record.state != SpeculationState::AtRisk || needs_basis_review(record) {
                continue;
            }
            for gate in view_gates(record, work) {
                if gate.result == GateResult::Red {
                    stacked
                        .entry((gate.target_id, gate.connection_id, gate.native_id))
                        .or_default()
                        .insert(work.step_id.clone());
                }
            }
        }
        Ok(stacked)
    }

    /// HS2-9FXASE: how much work the owner started provisionally, and how much of it
    /// was rebased onto a fix or reopened after a red gate. A ledger at its bound may
    /// have forgotten settled work, so its counts are not complete.
    pub(super) fn provisional_tally(
        &self,
        owner_id: &str,
    ) -> Result<hotsheet_ticketing::orchestration::ProvisionalTally, OrchestrationError> {
        let mut tally = hotsheet_ticketing::orchestration::ProvisionalTally::default();
        let Some(document) = self.provisional_store().read::<Document>(owner_id)? else {
            return Ok(tally);
        };
        let records = &document.ledger.records;
        tally.trimmed = records.len() >= crate::coordination::speculation::MAX_LEDGER_RECORDS;
        for record in records.values() {
            let happened =
                |kind: SpeculationEventKind| record.events.iter().any(|event| event.kind == kind);
            tally.started += 1;
            tally.rebased += u64::from(happened(SpeculationEventKind::Rebased));
            tally.reopened += u64::from(
                record.state == SpeculationState::Reopened
                    || happened(SpeculationEventKind::Reopened),
            );
        }
        Ok(tally)
    }

    /// Which work is provisional on which gate, from this machine's records. It
    /// contacts nothing and writes nothing.
    pub fn provisional_status(
        &self,
        owner_id: &str,
    ) -> Result<ProvisionalView, OrchestrationError> {
        let mut view = ProvisionalView {
            enabled: self.speculating(owner_id).is_some(),
            ..ProvisionalView::default()
        };
        let Some(document) = self.provisional_store().read::<Document>(owner_id)? else {
            return Ok(view);
        };
        for (assignment, record) in &document.ledger.records {
            let Some(work) = document.work.get(assignment) else {
                continue;
            };
            let row = view_work(record, work);
            for gate in &row.gates {
                match gate.result {
                    GateResult::Red if record.state == SpeculationState::AtRisk => {
                        let known = view.repair_first.iter_mut().find(|repair| {
                            repair.target_id == gate.target_id
                                && repair.connection_id == gate.connection_id
                                && repair.native_id == gate.native_id
                                && repair.commit == gate.commit
                        });
                        match known {
                            Some(repair) => repair.stacked.push(row.step_id.clone()),
                            None => view.repair_first.push(RepairFirst {
                                target_id: gate.target_id.clone(),
                                connection_id: gate.connection_id.clone(),
                                native_id: gate.native_id.clone(),
                                commit: gate.commit.clone(),
                                stacked: vec![row.step_id.clone()],
                            }),
                        }
                    }
                    GateResult::Superseded | GateResult::Cancelled | GateResult::Unknown
                        if record.state == SpeculationState::Provisional
                            && !view.reevaluate.contains(gate) =>
                    {
                        view.reevaluate.push(gate.clone());
                    }
                    _ => {}
                }
            }
            view.work.push(row);
        }
        view.work
            .sort_by_key(|row| (!live(row.state), row.recorded_at_ms, row.assignment.clone()));
        Ok(view)
    }

    /// The provisional work on one target ticket, for `run status`.
    pub(super) fn provisional_on_target(
        &self,
        owner_id: &str,
        target: &RunTarget,
    ) -> Option<ProvisionalWork> {
        let document = self
            .provisional_store()
            .read::<Document>(owner_id)
            .ok()
            .flatten()?;
        document
            .work
            .iter()
            .filter(|(_, work)| work.target == *target)
            .filter_map(|(assignment, work)| Some((document.ledger.records.get(assignment)?, work)))
            .max_by_key(|(record, work)| (live(record.state), work.recorded_at_ms))
            .map(|(record, work)| view_work(record, work))
    }

    /// The fix of a failed prerequisite invalidated this step's provisional work. The
    /// record and its history stay; the work is assigned again from confirmed state.
    /// It needs an identified actor and is audited. The run on the target is not
    /// touched: cancelling or handing it off is the run's own control (§26.14).
    pub fn readiness_reopen(
        &self,
        owner_id: &str,
        request: &ReopenProvisional,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<ProvisionalWork, OrchestrationError> {
        let Some(actor_id) = actor.and_then(|actor| actor.id.clone()) else {
            return Err(OrchestrationError::Invalid(
                "an identified actor is required to reopen provisional work",
            ));
        };
        if request.reason.is_empty()
            || request.reason.len() > MAX_REASON_BYTES
            || !request
                .reason
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
        {
            return Err(OrchestrationError::Invalid(
                "a reopen reason is a short lowercase code",
            ));
        }
        let step = self.plan_step(owner_id, &request.step_id)?;
        let now_ms = tx.clock.now_ms();
        let (row, change) =
            self.provisional_store()
                .update::<Document, _>(owner_id, |document| {
                    let found = of_step(document, &step.step_id)
                        .map(|(record, _)| (record.assignment.clone(), record.state));
                    let Some((assignment, state)) = found else {
                        return Err(OrchestrationError::Readiness(
                            ReadinessError::NotProvisional,
                        ));
                    };
                    // A confirmed base cannot invalidate the work built on it.
                    if state == SpeculationState::Confirmed {
                        return Err(OrchestrationError::Readiness(
                            ReadinessError::NotProvisional,
                        ));
                    }
                    let record = document
                        .ledger
                        .reopen(
                            &assignment,
                            &request.reason,
                            seconds(now_ms),
                            Some(&actor_id),
                        )
                        .map_err(|_| refused())?;
                    let work = document
                        .work
                        .get(&assignment)
                        .ok_or(OrchestrationError::Corrupt)?;
                    let changed = state != SpeculationState::Reopened;
                    let change = changed.then(|| Change {
                        step_id: work.step_id.clone(),
                        reason: "reopened",
                        gate_id: None,
                        dedupe: format!("provisional-{assignment}-{}", record.events.len()),
                    });
                    Ok(((view_work(&record, work), change), changed))
                })?;
        if let Some(change) = change {
            self.provisional_audit(
                owner_id,
                &step.target.target_id,
                actor,
                Audited {
                    action: "provisional_reopen",
                    outcome: AuditOutcome::Changed,
                    reason: &request.reason,
                    operation_id: Some(&row.operation_id),
                },
                tx,
            )?;
            self.provisional_publish(owner_id, vec![change], now_ms);
            self.provisional_note(
                owner_id,
                &step.ticket,
                format!(
                    "Provisional work reopened: plan step `{}` (operation `{}`) by `{actor_id}` \
                     with reason `{}`. Its record is kept.",
                    step.step_id, row.operation_id, request.reason
                ),
                tx,
            );
            if self.redo_reopened(owner_id) {
                self.provisional_redo_reopened(owner_id, tx);
            } else {
                self.provisional_reopen_decision(
                    owner_id,
                    &step.ticket,
                    &row.step_id,
                    &row.operation_id,
                    tx,
                );
            }
        }
        Ok(row)
    }
}
