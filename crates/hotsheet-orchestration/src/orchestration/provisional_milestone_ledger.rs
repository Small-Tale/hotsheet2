//! HS2-VPD0ZV: recheck and hold the ledger of speculative milestone work.

use super::*;
use hotsheet_ticketing::orchestration::{Run, RunState};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MilestoneCheckState {
    Confirmed,
    Pending,
    Changed,
    Unverified,
}

pub(super) struct MilestoneCheck {
    pub(super) proof: MilestoneProof,
    operation_id: String,
    pub(super) revision: u64,
    pub(super) state: MilestoneCheckState,
}

impl MilestoneCheck {
    pub(super) fn matches(&self, work: &WorkRecord) -> bool {
        self.matches_snapshot(
            work.milestone_proof.as_ref(),
            &work.operation_id,
            work.milestone_check_revision,
        )
    }

    fn matches_snapshot(
        &self,
        proof: Option<&MilestoneProof>,
        operation_id: &str,
        revision: u64,
    ) -> bool {
        proof == Some(&self.proof) && operation_id == self.operation_id && revision == self.revision
    }
}

pub(super) fn require_milestone_recovery(
    assignment: &str,
    work: &mut WorkRecord,
) -> Option<Change> {
    if std::mem::replace(&mut work.milestone_recovery_required, true) {
        return None;
    }
    Some(Change {
        step_id: work.step_id.clone(),
        reason: "reevaluate",
        gate_id: None,
        dedupe: format!("provisional-{assignment}-milestone-evidence-changed"),
    })
}

pub(super) fn set_milestone_unverified(
    assignment: &str,
    work: &mut WorkRecord,
    unverified: bool,
) -> Option<Change> {
    if std::mem::replace(&mut work.milestone_unverified, unverified) == unverified {
        return None;
    }
    Some(Change {
        step_id: work.step_id.clone(),
        reason: if unverified {
            "reevaluate"
        } else {
            "provisional"
        },
        gate_id: None,
        dedupe: format!(
            "provisional-{assignment}-milestone-check-{}",
            work.milestone_check_revision
        ),
    })
}

impl OrchestrationRuntime {
    /// A target or plan event may change membership even when no gate just changed.
    pub(in crate::orchestration) fn provisional_milestone_follow(
        &self,
        owner_id: &str,
        target_id: Option<&str>,
        tx: &mut Transaction<'_>,
    ) -> bool {
        if let Ok(checks) = self.check_provisional_milestones(owner_id, target_id, false, tx)
            && !checks.is_empty()
        {
            return self
                .provisional_apply(owner_id, tx.clock.now_ms(), &checks)
                .is_ok_and(|count| {
                    count != 0
                        && checks
                            .values()
                            .any(|check| check.state == MilestoneCheckState::Confirmed)
                });
        }
        false
    }

    /// A disconnected feed cannot provide current membership. Keep the affected
    /// assignments held until a fresh read on reconnect.
    pub(in crate::orchestration) fn note_milestone_target_unreachable(
        &self,
        owner_id: &str,
        target_id: &str,
        tx: &mut Transaction<'_>,
    ) {
        if let Ok(checks) = self.check_provisional_milestones(owner_id, Some(target_id), true, tx)
            && !checks.is_empty()
        {
            let _ = self.provisional_apply(owner_id, tx.clock.now_ms(), &checks);
        }
    }

    /// A membership event can clear a run on another target whose ticket already
    /// reported completion. Re-read that ticket through the ordinary run sync.
    pub(in crate::orchestration) fn sync_confirmed_milestone_runs(
        &self,
        owner_id: &str,
        tx: &mut Transaction<'_>,
    ) {
        let Ok(Some(document)) = self.provisional_store().read::<Document>(owner_id) else {
            return;
        };
        let confirmed: BTreeSet<_> = document
            .work
            .iter()
            .filter_map(|(assignment, work)| {
                let record = document.ledger.records.get(assignment)?;
                (work.milestone_proof.is_some() && record.state == SpeculationState::Confirmed)
                    .then_some(work.operation_id.as_str())
            })
            .collect();
        if !confirmed.is_empty()
            && let Ok(runs) = self.runs().list(owner_id, false)
        {
            for run in runs.iter().filter(|run| {
                !run.state.is_terminal()
                    && confirmed.contains(run.operation_id.as_str())
                    && run.observed.as_ref().is_some_and(|seen| {
                        matches!(seen.status.as_str(), "completed" | "verified" | "archive")
                    })
            }) {
                if let Some(actor) = super::super::watch::supervisor(run) {
                    let _ = self.run_sync(owner_id, &run.run_id, Some(&actor), tx);
                }
            }
        }
    }

    pub(in crate::orchestration) fn milestone_run_pending(
        &self,
        owner_id: &str,
        operation_id: &str,
    ) -> Result<bool, OrchestrationError> {
        let Some(document) = self.provisional_store().read::<Document>(owner_id)? else {
            return Ok(false);
        };
        Ok(document.work.iter().any(|(assignment, work)| {
            work.operation_id == operation_id
                && work.milestone_proof.is_some()
                && document
                    .ledger
                    .records
                    .get(assignment)
                    .is_none_or(|record| record.state != SpeculationState::Confirmed)
        }))
    }

    pub(in crate::orchestration) fn guard_milestone_operation(
        &self,
        owner_id: &str,
        step_id: &str,
        operation_id: &str,
    ) -> Result<(), OrchestrationError> {
        let Some(document) = self.provisional_store().read::<Document>(owner_id)? else {
            return Ok(());
        };
        if let Some((record, work)) = of_step(&document, step_id)
            && live(record.state)
            && work.milestone_proof.is_some()
            && (work.operation_id != operation_id || work.milestone_recovery_required)
        {
            return Err(OrchestrationError::Readiness(
                ReadinessError::ProvisionalRefused,
            ));
        }
        Ok(())
    }

    pub(in crate::orchestration) fn held_milestone_tickets(
        &self,
        owner_id: &str,
    ) -> Result<Vec<RunTarget>, OrchestrationError> {
        let Some(document) = self.provisional_store().read::<Document>(owner_id)? else {
            return Ok(Vec::new());
        };
        Ok(document
            .current_work()
            .into_values()
            .filter(|(record, work)| {
                work.milestone_proof.is_some()
                    && (live(record.state) || awaiting_milestone_replacement(record, work))
            })
            .map(|(_, work)| work.target.clone())
            .collect())
    }

    /// A newly confirmed dispatch may supersede a reopened proof once it completes.
    pub(in crate::orchestration) fn record_milestone_replacement(
        &self,
        owner_id: &str,
        step: &PlanStep,
        operation_id: &str,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<(), OrchestrationError> {
        let store = self.provisional_store();
        let Some(document) = store.read::<Document>(owner_id)? else {
            return Ok(());
        };
        let Some((reopened, work)) = of_step(&document, &step.step_id) else {
            return Ok(());
        };
        if !awaiting_milestone_replacement(reopened, work) {
            return Ok(());
        }
        self.confirm_milestone_replacement(owner_id, step, actor, tx)?;
        store.update::<Document, _>(owner_id, |document| {
            let Some((record, work)) = of_step(document, &step.step_id) else {
                return Err(OrchestrationError::Conflict);
            };
            if record.state != SpeculationState::Reopened
                || record.assignment != reopened.assignment
            {
                return Err(OrchestrationError::Conflict);
            }
            if work.milestone_recovery_resolved
                || work.operation_id == operation_id
                || work.milestone_replacement_operation.as_deref() == Some(operation_id)
            {
                return Ok(((), false));
            }
            let assignment = record.assignment.clone();
            let work = document
                .work
                .get_mut(&assignment)
                .ok_or(OrchestrationError::Corrupt)?;
            work.milestone_replacement_operation = Some(operation_id.into());
            Ok(((), true))
        })
    }

    /// Keep a completed replacement's release after the run history ages out.
    pub(in crate::orchestration) fn finish_milestone_replacement(
        &self,
        owner_id: &str,
        run: &Run,
    ) -> bool {
        if run.state != RunState::Completed {
            return false;
        }
        let settle =
            || {
                let store = self.provisional_store();
                let Some(document) = store.read::<Document>(owner_id)? else {
                    return Ok(false);
                };
                let matches = |work: &WorkRecord| {
                    !work.milestone_recovery_resolved
                        && work.milestone_replacement_operation.as_deref()
                            == Some(run.operation_id.as_str())
                };
                if !document.work.values().any(matches) {
                    return Ok(false);
                }
                let sites = self.project_sites(owner_id)?;
                store.update::<Document, _>(owner_id, |document| {
                    let mut changed = false;
                    for work in document.work.values_mut().filter(|work| {
                        matches(work) && sites.same_ticket(&run.target, &work.target)
                    }) {
                        work.milestone_recovery_resolved = true;
                        changed = true;
                    }
                    Ok((changed, changed))
                })
            };
        match settle() {
            Ok(changed) => changed,
            Err(error) => {
                tracing::warn!(
                    checkout_id = owner_id,
                    run_id = run.run_id.as_str(),
                    error = error.code(),
                    "could not record completed milestone replacement"
                );
                false
            }
        }
    }

    /// Recover a replacement whose run completed just before an interruption.
    pub(super) fn reconcile_milestone_replacements(
        &self,
        owner_id: &str,
        now_ms: u64,
    ) -> Result<(), OrchestrationError> {
        let Some(document) = self.provisional_store().read::<Document>(owner_id)? else {
            return Ok(());
        };
        let pending: BTreeSet<_> = document
            .current_work()
            .into_values()
            .filter(|(record, work)| awaiting_milestone_replacement(record, work))
            .filter_map(|(_, work)| work.milestone_replacement_operation.as_deref())
            .collect();
        if !pending.is_empty() {
            let mut changed = false;
            for run in self.runs().list(owner_id, false)? {
                if pending.contains(run.operation_id.as_str()) {
                    changed |= self.finish_milestone_replacement(owner_id, &run);
                }
            }
            if changed {
                self.readiness_reevaluate(owner_id, now_ms);
            }
        }
        Ok(())
    }

    pub(in crate::orchestration) fn milestone_watch_targets(
        &self,
        owner_id: &str,
    ) -> BTreeMap<String, MutationActor> {
        let Some(document) = self
            .provisional_store()
            .read::<Document>(owner_id)
            .ok()
            .flatten()
        else {
            return BTreeMap::new();
        };
        let mut targets = BTreeMap::new();
        for (assignment, work) in &document.work {
            let Some(proof) = &work.milestone_proof else {
                continue;
            };
            let Some(record) = document
                .ledger
                .records
                .get(assignment)
                .filter(|record| live(record.state))
            else {
                continue;
            };
            if let Ok(actor) = MutationActor::parse("system", Some(record.worker.clone())) {
                for id in proof.targets() {
                    targets.entry(id.into()).or_insert_with(|| actor.clone());
                }
            }
        }
        targets
    }

    pub(super) fn check_provisional_milestones(
        &self,
        owner_id: &str,
        target_id: Option<&str>,
        known_unavailable: bool,
        tx: &mut Transaction<'_>,
    ) -> Result<BTreeMap<String, MilestoneCheck>, OrchestrationError> {
        let mut checks = BTreeMap::new();
        let Some(document) = self.provisional_store().read::<Document>(owner_id)? else {
            return Ok(checks);
        };
        let wanted: Vec<_> = document
            .work
            .iter()
            .filter(|(assignment, work)| {
                !work.milestone_recovery_required
                    && work
                        .milestone_proof
                        .as_ref()
                        .is_some_and(|proof| target_id.is_none_or(|id| proof.involves(id)))
                    && document
                        .ledger
                        .records
                        .get(*assignment)
                        .is_some_and(|record| live(record.state))
            })
            .map(|(assignment, _)| assignment.clone())
            .collect();
        if wanted.is_empty() {
            return Ok(checks);
        }
        // Reserve a monotonic check number before any remote read. An older success
        // cannot clear a hold after a newer check starts, even in another process.
        let live_work = self
            .provisional_store()
            .update::<Document, _>(owner_id, |document| {
                let mut work = Vec::new();
                for assignment in wanted {
                    if !document
                        .ledger
                        .records
                        .get(&assignment)
                        .is_some_and(|record| live(record.state))
                    {
                        continue;
                    }
                    let Some(recorded) = document.work.get_mut(&assignment) else {
                        continue;
                    };
                    if recorded.milestone_recovery_required {
                        continue;
                    }
                    recorded.milestone_check_revision = recorded
                        .milestone_check_revision
                        .checked_add(1)
                        .ok_or(OrchestrationError::Conflict)?;
                    work.push((assignment, recorded.clone()));
                }
                let changed = !work.is_empty();
                Ok((work, changed))
            })?;
        let policy = (!known_unavailable)
            .then(|| self.speculating(owner_id))
            .flatten();
        let runs = if policy.is_some() {
            self.runs().list(owner_id, false)?
        } else {
            Vec::new()
        };
        for (assignment, work) in live_work {
            let Some(expected) = &work.milestone_proof else {
                continue;
            };
            let actor = runs
                .iter()
                .find(|run| run.operation_id == work.operation_id)
                .and_then(super::super::watch::supervisor);
            let Some((policy, actor)) = policy.as_ref().zip(actor.as_ref()) else {
                checks.insert(
                    assignment.clone(),
                    MilestoneCheck {
                        proof: expected.clone(),
                        operation_id: work.operation_id.clone(),
                        revision: work.milestone_check_revision,
                        state: MilestoneCheckState::Unverified,
                    },
                );
                continue;
            };
            let verdict = self
                .plan_step(owner_id, &work.step_id)
                .and_then(|step| self.milestone_standing(owner_id, &step, policy, Some(actor), tx));
            let state = match verdict {
                Ok(Some(current)) if current.proof != *expected => MilestoneCheckState::Changed,
                Ok(Some(current)) if current.requires_recovery => MilestoneCheckState::Changed,
                Ok(Some(current))
                    if current.holds && current.all_recorded_gates_green(&work.bases) =>
                {
                    MilestoneCheckState::Confirmed
                }
                Ok(Some(current))
                    if matches!(
                        current.standing.refusal.as_deref(),
                        Some(
                            "target_speculation_disabled"
                                | "prerequisite_speculation_not_allowed"
                                | "target_unreachable"
                                | "milestone_registry_conflict"
                                | "milestone_unavailable"
                        )
                    ) =>
                {
                    MilestoneCheckState::Unverified
                }
                Ok(Some(_)) => MilestoneCheckState::Pending,
                Ok(None) | Err(OrchestrationError::Readiness(ReadinessError::StepNotFound)) => {
                    MilestoneCheckState::Changed
                }
                Err(_) => MilestoneCheckState::Unverified,
            };
            checks.insert(
                assignment,
                MilestoneCheck {
                    proof: expected.clone(),
                    operation_id: work.operation_id,
                    revision: work.milestone_check_revision,
                    state,
                },
            );
        }
        Ok(checks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::speculation::MAX_LEDGER_RECORDS;
    use hotsheet_ticketing::orchestration::Retiring;

    fn test_proof() -> MilestoneProof {
        serde_json::from_value(serde_json::json!({
            "milestones": [],
            "revisions": {"step-1": 1},
            "targets": ["target-1"]
        }))
        .unwrap()
    }

    fn record_attempt(
        document: &mut Document,
        step_id: &str,
        ordinal: usize,
        recorded_at_ms: u64,
        state: SpeculationState,
    ) {
        let assignment = format!("{step_id}-{ordinal}");
        let work: WorkRecord = serde_json::from_value(serde_json::json!({
            "step_id": step_id,
            "ticket": {"connection_id": "source", "native_id": step_id},
            "target": {"target_id": "target-1", "connection_id": "source", "native_id": step_id},
            "operation_id": assignment,
            "recorded_at_ms": recorded_at_ms,
            "bases": [],
            "milestone_proof": test_proof(),
        }))
        .unwrap();
        document.ledger.records.insert(
            assignment.clone(),
            SpeculativeRecord {
                assignment: assignment.clone(),
                ticket: TicketRef {
                    connection_id: work.ticket.connection_id.clone(),
                    native_id: work.ticket.native_id.clone(),
                },
                slug: step_id.into(),
                worker: "synthetic-worker".into(),
                base: "a".repeat(40),
                depth: 1,
                integration: IntegrationRule::Parked,
                gates: Vec::new(),
                state,
                risks: Vec::new(),
                reopen_reason: None,
                events: Vec::new(),
            },
        );
        document.work.insert(assignment, work);
    }

    #[test]
    fn hs2_vpd0zv_a_delayed_check_cannot_clear_a_newer_hold() {
        let proof = test_proof();
        let earlier = MilestoneCheck {
            proof: proof.clone(),
            operation_id: "first".into(),
            revision: 1,
            state: MilestoneCheckState::Confirmed,
        };
        let newer = MilestoneCheck {
            proof: proof.clone(),
            operation_id: "first".into(),
            revision: 2,
            state: MilestoneCheckState::Unverified,
        };
        assert!(earlier.matches_snapshot(Some(&proof), "first", 1));
        assert!(newer.matches_snapshot(Some(&proof), "first", 2));
        assert!(!earlier.matches_snapshot(Some(&proof), "first", 2));
        assert!(!newer.matches_snapshot(None, "first", 2));
        assert!(!earlier.matches_snapshot(Some(&proof), "replacement", 1));
    }

    #[test]
    fn hs2_vpd0zv_retirement_preserves_the_latest_unresolved_hold() {
        let mut document = Document::default();
        record_attempt(
            &mut document,
            "00-step",
            9,
            500,
            SpeculationState::Confirmed,
        );
        record_attempt(
            &mut document,
            "00-step",
            10,
            100,
            SpeculationState::Reopened,
        );
        let (record, _) = of_step(&document, "00-step").unwrap();
        assert_eq!(record.assignment, "00-step-10");

        for id in 0..MAX_LEDGER_RECORDS - 1 {
            record_attempt(
                &mut document,
                &format!("other-{id}"),
                1,
                500,
                SpeculationState::Confirmed,
            );
        }
        assert!(document.retire());
        assert_eq!(document.work.len(), MAX_LEDGER_RECORDS);
        let (record, work) = of_step(&document, "00-step").unwrap();
        assert!(awaiting_milestone_replacement(record, work));
        assert!(!document.work.contains_key("00-step-9"));

        document
            .work
            .get_mut("00-step-10")
            .unwrap()
            .milestone_recovery_resolved = true;
        record_attempt(
            &mut document,
            "another",
            1,
            600,
            SpeculationState::Confirmed,
        );
        assert!(document.retire());
        assert_eq!(document.work.len(), MAX_LEDGER_RECORDS);
        assert!(!document.work.contains_key("00-step-10"));
    }
}
