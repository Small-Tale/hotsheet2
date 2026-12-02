//! HS2-VPD0ZV: current, qualified evidence for speculative milestone work.

use std::collections::{BTreeMap, BTreeSet};

use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::orchestration::{
    GateFacts, GateState, MAX_MILESTONE_MEMBERS, MilestoneKey, MilestoneRule, PlanFacts, PlanStep,
    PolicyBody, Prerequisite, ProjectSites, ProvisionalBasis, ProvisionalStanding, ReadinessError,
    ReadinessLevel, SpeculationInputs, TargetAction, TargetFailure, TicketKey, TicketSeen,
    evaluate_plan, expand_speculative_milestone, provisional_standings,
    speculative_prerequisite_settled, ticket_key,
};
use hotsheet_ticketing::provisional::IntegrationRule;
use serde::{Deserialize, Serialize};

use super::milestone_reads::SpeculationMilestoneRead;
use super::*;

/// Qualified identities only. Read times and membership presentation do not change proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MilestoneProof {
    milestones: Vec<MilestoneMembership>,
    revisions: BTreeMap<String, u32>,
    targets: Vec<String>,
}

impl MilestoneProof {
    pub(super) fn involves(&self, target_id: &str) -> bool {
        self.targets.iter().any(|id| id == target_id)
    }

    pub(super) fn targets(&self) -> impl Iterator<Item = &str> {
        self.targets.iter().map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MilestoneMembership {
    key: MilestoneKey,
    rule: MilestoneRule,
    tickets: Vec<TicketKey>,
}

pub(super) struct MilestoneScope {
    pub(super) steps: Vec<PlanStep>,
    pub(super) targets: BTreeSet<String>,
    pub(super) registry: BTreeMap<(MilestoneKey, MilestoneRule), SpeculationMilestoneRead>,
    named_tickets: BTreeMap<TicketKey, TicketSeen>,
    revisions: BTreeMap<String, u32>,
}

pub(super) struct MilestoneStanding {
    pub(super) proof: MilestoneProof,
    pub(super) standing: ProvisionalStanding,
    pub(super) holds: bool,
    pub(super) requires_recovery: bool,
    pub(super) integration: Option<IntegrationRule>,
    gates: BTreeMap<TicketKey, GateFacts>,
    commit_gates: BTreeMap<(TicketKey, String), GateFacts>,
}

impl MilestoneStanding {
    /// Require every recorded gate identity against the same current plan reading.
    pub(super) fn all_recorded_gates_green(&self, bases: &[ProvisionalBasis]) -> bool {
        !bases.is_empty()
            && bases.iter().all(|basis| {
                let key = (
                    basis.target_id.clone(),
                    basis.connection_id.clone(),
                    basis.native_id.clone(),
                );
                let latest = self.gates.get(&key);
                let gate = if basis.pinned || latest.is_some_and(|gate| gate.commits.len() > 1) {
                    self.commit_gates.get(&(key, basis.commit.clone()))
                } else {
                    latest
                };
                gate.is_some_and(|gate| {
                    gate.ci == GateState::Passed
                        && gate.commits.as_slice() == [basis.commit.as_str()]
                        && !basis.gate_ids.is_empty()
                        && gate.gate_ids.len() == basis.gate_ids.len()
                        && gate.gate_ids.iter().all(|id| basis.gate_ids.contains(id))
                })
            })
    }
}

impl MilestoneScope {
    pub(super) fn proof(&self) -> MilestoneProof {
        MilestoneProof {
            milestones: self
                .registry
                .iter()
                .map(|((key, rule), read)| MilestoneMembership {
                    key: key.clone(),
                    rule: *rule,
                    tickets: read.tickets.keys().cloned().collect(),
                })
                .collect(),
            revisions: self.revisions.clone(),
            targets: self.targets.iter().cloned().collect(),
        }
    }

    pub(super) fn members(&self) -> impl Iterator<Item = (&TicketKey, &TicketSeen)> {
        self.named_tickets
            .iter()
            .chain(self.registry.values().flat_map(|read| &read.tickets))
    }

    pub(super) fn registries(
        &self,
    ) -> impl Iterator<Item = (&MilestoneKey, &SpeculationMilestoneRead)> {
        self.registry.iter().filter_map(|((key, rule), read)| {
            let member_read = (key.clone(), MilestoneRule::MembersFinished);
            (*rule == MilestoneRule::MembersFinished || !self.registry.contains_key(&member_read))
                .then_some((key, read))
        })
    }

    pub(super) fn includes_step(&self, step_id: &str) -> bool {
        self.revisions.contains_key(step_id)
    }

    /// Keep the authoritative registry rule separate from the projected ticket edges.
    pub(super) fn project(&self, facts: &PlanFacts) -> Result<(Vec<PlanStep>, bool), &'static str> {
        let mut milestones_hold = true;
        let mut projected = self.steps.clone();
        for step in &mut projected {
            if !self.includes_step(&step.step_id) {
                continue;
            }
            let mut prerequisites = Vec::new();
            for prerequisite in &step.prerequisites {
                if matches!(prerequisite, Prerequisite::Milestone { .. }) {
                    let (holds, members) = expand_speculative_milestone(prerequisite, facts)?;
                    milestones_hold &= holds;
                    prerequisites.extend(members);
                } else {
                    milestones_hold &= speculative_prerequisite_settled(prerequisite, facts);
                    prerequisites.push(prerequisite.clone());
                }
            }
            step.prerequisites = prerequisites;
        }
        Ok((projected, milestones_hold))
    }

    pub(super) fn unchanged_plan(&self, current: &[PlanStep]) -> bool {
        // A newly planned member can introduce an edge even if every old step
        // kept its revision. Check the same plan used for the whole traversal.
        self.steps == current
    }
}

/// Match a prerequisite to the step working it, keeping the exact target in evidence.
fn step_index<'a>(
    sites: &ProjectSites,
    steps: &'a [PlanStep],
) -> BTreeMap<TicketKey, &'a PlanStep> {
    steps
        .iter()
        .map(|step| (sites.ticket_key(&step.target), step))
        .collect()
}

/// A milestone cannot appear through membership until a direct or ticket-nested
/// milestone is already in scope. Pure probing keeps ordinary work's reads unchanged.
fn has_milestone(
    root: &PlanStep,
    index: &BTreeMap<TicketKey, &PlanStep>,
    sites: &ProjectSites,
) -> bool {
    let mut pending = vec![root];
    let mut visited = BTreeSet::new();
    while let Some(step) = pending.pop() {
        if !visited.insert(&step.step_id) {
            continue;
        }
        for prerequisite in &step.prerequisites {
            if matches!(prerequisite, Prerequisite::Milestone { .. }) {
                return true;
            }
            if let Some(key) = prerequisite.ticket_key()
                && let Some(nested) = index.get(&sites.canonical(&key))
            {
                pending.push(nested);
            }
        }
    }
    false
}

impl OrchestrationRuntime {
    /// A confirmed replacement may release a reopening hold only if its current
    /// prerequisites hold on a fresh authority read.
    pub(super) fn confirm_milestone_replacement(
        &self,
        owner_id: &str,
        root: &PlanStep,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<(), OrchestrationError> {
        let tag = self.opt_out_tag(owner_id).unwrap_or_else(|| {
            hotsheet_ticketing::orchestration::Speculation::default().opt_out_tag
        });
        let Some(scope) = self.read_milestone_speculation_scope(owner_id, root, &tag, actor, tx)?
        else {
            return Ok(());
        };
        let plan = self.plan();
        let facts = self.plan_facts(
            &plan,
            owner_id,
            &scope.steps,
            tx.clock.now_ms(),
            Some(&scope),
        )?;
        let current: Vec<_> = plan
            .records(owner_id)?
            .into_iter()
            .map(|record| record.step)
            .collect();
        if !scope.unchanged_plan(&current) {
            return Err(OrchestrationError::Readiness(ReadinessError::PlanConflict));
        }
        if !scope.project(&facts).is_ok_and(|(_, holds)| holds) {
            return Err(OrchestrationError::Readiness(
                ReadinessError::ProvisionalRefused,
            ));
        }
        Ok(())
    }

    /// Read and decide the same scope on both dispatch paths and during reconciliation.
    pub(super) fn milestone_standing(
        &self,
        owner_id: &str,
        root: &PlanStep,
        policy: &PolicyBody,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<Option<MilestoneStanding>, OrchestrationError> {
        let Some(scope) = self.read_milestone_speculation_scope(
            owner_id,
            root,
            &policy.speculation.opt_out_tag,
            actor,
            tx,
        )?
        else {
            return Ok(None);
        };
        let refused = |code: &str| {
            let registry_changed = matches!(code, "milestone_open" | "milestone_not_planned");
            MilestoneStanding {
                proof: scope.proof(),
                standing: ProvisionalStanding {
                    refusal: Some(if registry_changed {
                        "milestone_not_speculated".into()
                    } else {
                        code.into()
                    }),
                    ..ProvisionalStanding::default()
                },
                holds: false,
                requires_recovery: registry_changed || code == "speculation_opted_out",
                integration: None,
                gates: BTreeMap::new(),
                commit_gates: BTreeMap::new(),
            }
        };
        if scope
            .members()
            .any(|(_, ticket)| ticket.opted_out != Some(false))
        {
            return Ok(Some(refused("speculation_opted_out")));
        }
        let mut effective = policy.clone();
        let mut targets = BTreeMap::new();
        for id in &scope.targets {
            if !policy.speculation_allowed(id) {
                return Ok(Some(refused("prerequisite_speculation_not_allowed")));
            }
            let target = Self::target_ref(owner_id, id)?;
            let setting = self.target_speculation(&target, actor, tx)?;
            if !setting.enabled {
                return Ok(Some(refused("target_speculation_disabled")));
            }
            effective.speculation.max_depth =
                effective.speculation.max_depth.min(setting.max_depth);
            targets.insert(id.clone(), setting);
        }
        let plan = self.plan();
        let current: Vec<_> = plan
            .records(owner_id)?
            .into_iter()
            .map(|record| record.step)
            .collect();
        if !scope.unchanged_plan(&current) || self.speculating(owner_id).as_ref() != Some(policy) {
            return Err(OrchestrationError::Conflict);
        }
        let mut facts = self.plan_facts(
            &plan,
            owner_id,
            &scope.steps,
            tx.clock.now_ms(),
            Some(&scope),
        )?;
        let (projected, holds) = match scope.project(&facts) {
            Ok(projected) => projected,
            Err(code) => return Ok(Some(refused(code))),
        };
        // A running prerequisite can still have pending bases of its own.
        // Evaluate those edges without changing the externally visible plan.
        for step in &projected {
            if scope.includes_step(&step.step_id) {
                facts.active.remove(&ticket_key(&step.target));
            }
        }
        let answers = evaluate_plan(&projected, &facts);
        let mut standings = provisional_standings(
            &answers,
            &facts,
            &SpeculationInputs {
                policy: &effective,
                targets: &targets,
            },
        );
        let mut standing = standings.remove(&root.step_id).unwrap_or_default();
        if standing.allowed {
            for answer in &answers {
                if answer.step.step_id == root.step_id || !scope.includes_step(&answer.step.step_id)
                {
                    continue;
                }
                match answer.level {
                    ReadinessLevel::Provisional => {
                        let Some(nested) = standings.remove(&answer.step.step_id) else {
                            return Ok(Some(refused("nested_prerequisite_unverified")));
                        };
                        if !nested.allowed {
                            return Ok(Some(refused(
                                nested.refusal.as_deref().unwrap_or("speculation_refused"),
                            )));
                        }
                        for base in nested.bases {
                            if !standing.bases.iter().any(|known| {
                                known.target_id == base.target_id
                                    && known.connection_id == base.connection_id
                                    && known.native_id == base.native_id
                                    && known.commit == base.commit
                                    && known.pinned == base.pinned
                            }) {
                                standing.bases.push(base);
                            }
                        }
                    }
                    ReadinessLevel::Blocked | ReadinessLevel::Stale | ReadinessLevel::Cyclic => {
                        return Ok(Some(refused("nested_prerequisite_unverified")));
                    }
                    _ => {}
                }
            }
        }
        if standing.bases.is_empty() && !holds {
            standing.allowed = false;
        }
        Ok(Some(MilestoneStanding {
            proof: scope.proof(),
            standing,
            holds,
            requires_recovery: false,
            integration: targets
                .get(&root.target.target_id)
                .map(|target| target.integration),
            gates: facts.gates,
            commit_gates: facts.commit_gates,
        }))
    }

    /// Walk the current plan and expand members only after an exact authorized read.
    fn read_milestone_speculation_scope(
        &self,
        owner_id: &str,
        root: &PlanStep,
        opt_out_tag: &str,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<Option<MilestoneScope>, OrchestrationError> {
        let plan = self.plan();
        let steps: Vec<_> = plan
            .records(owner_id)?
            .into_iter()
            .map(|record| record.step)
            .collect();
        let sites = plan.sites(owner_id)?;
        let index = step_index(&sites, &steps);
        if !steps.iter().any(|step| step == root) {
            return Err(OrchestrationError::Readiness(ReadinessError::PlanConflict));
        }
        if !has_milestone(root, &index, &sites) {
            return Ok(None);
        }
        let mut steps_to_visit = vec![root];
        let mut targets = BTreeSet::new();
        let mut revisions = BTreeMap::new();
        let mut named = BTreeSet::new();
        let mut registry: BTreeMap<(MilestoneKey, MilestoneRule), SpeculationMilestoneRead> =
            BTreeMap::new();
        let mut remaining_members = MAX_MILESTONE_MEMBERS;
        while let Some(step) = steps_to_visit.pop() {
            if revisions
                .insert(step.step_id.clone(), step.revision)
                .is_some()
            {
                continue;
            }
            if revisions.len() > MAX_MILESTONE_MEMBERS {
                return Err(OrchestrationError::Observation(
                    TargetFailure::ResponseLimit,
                ));
            }
            targets.insert(step.target.target_id.clone());
            named.insert(ticket_key(&step.target));
            for prerequisite in &step.prerequisites {
                let keys = match prerequisite {
                    Prerequisite::Milestone {
                        target_id,
                        milestone_id,
                        rule,
                        ..
                    } => {
                        let key = (target_id.clone(), milestone_id.clone());
                        targets.insert(target_id.clone());
                        let scoped = (key.clone(), *rule);
                        if let Some(read) = registry.get(&scoped) {
                            read.tickets.keys().cloned().collect()
                        } else {
                            if registry.len() >= MAX_MILESTONE_MEMBERS {
                                return Err(OrchestrationError::Observation(
                                    TargetFailure::ResponseLimit,
                                ));
                            }
                            let target = Self::target_ref(owner_id, target_id)?;
                            let authorized = self.authorize(
                                &target,
                                actor,
                                ActionRequest::new(TargetAction::TicketsRead),
                                tx,
                            )?;
                            let outcome = self
                                .read_speculation_milestone_authorized(
                                    &authorized,
                                    &key,
                                    *rule,
                                    opt_out_tag,
                                    &mut remaining_members,
                                    tx,
                                )
                                .and_then(|read| {
                                    let agrees = registry.iter().all(|((known_key, _), known)| {
                                        known_key != &key
                                            || (known.registry.state == read.registry.state
                                                && known.registry.closed_reason
                                                    == read.registry.closed_reason)
                                    });
                                    if agrees {
                                        Ok(read)
                                    } else {
                                        Err(OrchestrationError::Observation(
                                            TargetFailure::InvalidResponse,
                                        ))
                                    }
                                });
                            self.finish(&target, &authorized, &outcome, tx)?;
                            let read = outcome?;
                            let keys = read.tickets.keys().cloned().collect();
                            registry.insert(scoped, read);
                            keys
                        }
                    }
                    _ => {
                        let keys: Vec<_> = prerequisite.ticket_key().into_iter().collect();
                        named.extend(keys.iter().cloned());
                        keys
                    }
                };
                for key in keys {
                    targets.insert(key.0.clone());
                    if let Some(nested) = index.get(&sites.canonical(&key)) {
                        steps_to_visit.push(nested);
                    }
                }
            }
        }
        let members: BTreeSet<_> = registry
            .values()
            .flat_map(|read| read.tickets.keys().cloned())
            .collect();
        if named.difference(&members).count() > remaining_members {
            return Err(OrchestrationError::Observation(
                TargetFailure::ResponseLimit,
            ));
        }
        let mut named_tickets = BTreeMap::new();
        for key in named.difference(&members) {
            let (target_id, connection_id, native_id) = key;
            let reference = Self::target_ref(owner_id, target_id)?;
            let authorized = self.authorize(
                &reference,
                actor,
                ActionRequest::new(TargetAction::TicketsRead),
                tx,
            )?;
            let ticket = TargetTicket {
                target_id: target_id.clone(),
                connection_id: connection_id.clone(),
                native_id: native_id.clone(),
            };
            let outcome =
                self.read_speculation_ticket_authorized(&authorized, &ticket, opt_out_tag, tx);
            self.finish(&reference, &authorized, &outcome, tx)?;
            named_tickets.insert(key.clone(), outcome?);
        }
        Ok(Some(MilestoneScope {
            steps,
            targets,
            registry,
            named_tickets,
            revisions,
        }))
    }
}
