//! HS2-42TARA: the plan of prerequisites and the readiness computed from this
//! machine's records.
//!
//! Reads (`readiness`, `readiness_plan`, `ready_work`) contact no target, pass no
//! gate and write nothing. Defining and refreshing read target tickets through the
//! gate. A level change is published once to the owner's run event stream, and it is
//! recomputed where run, gate and validation changes are published, never on a timer.
use std::collections::{BTreeMap, BTreeSet};

use hotsheet_model::NoteKind;
use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::orchestration::{
    AuditOutcome, AuditRecord, GateFacts, GateFilter, GateRequirement, MAX_STEP_RESOURCES,
    MilestoneFacts, MilestoneKey, MilestoneRule, MilestoneSeen, MilestoneUpdate, NewPlanStep,
    PlanFacts, PlanRegistry, PlanStep, Prerequisite, ProvisionalStanding, ReadinessError,
    ReadinessLevel, ReadinessReason, ResourceNeed, RunEvent, RunEventJournal, RunEventKind,
    RunEventSource, RunTarget, RunTicket, RunUnreachable, StepReadiness, StepRequirements,
    TargetAction, TargetOpError, TicketFacts, TicketKey, TicketSeen, TicketUpdate,
    ValidationRegistry, evaluate_plan, summarize, ticket_key, validate_milestone_request,
    validate_needs,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::milestone_speculation::MilestoneScope;
use super::runs::{field_ms, text};
use super::tickets::{identifier, native};
use super::*;

/// HS2-SQS266: the `reason` of the `readiness` event that publishes a step's removal.
pub const STEP_REMOVED: &str = "removed";

/// HS2-YFPZFP: the reason of a scheduler run cancelled because its step was removed.
pub const STEP_REMOVED_RUN: &str = "step_removed";

/// A prerequisite as a caller names it. Native ids may be slugs; the plan stores the
/// provider's canonical id.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PrerequisiteRequest {
    Ticket {
        target_id: String,
        connection_id: String,
        native_id: String,
        #[serde(default)]
        gates: GateRequirement,
        #[serde(default)]
        commit: Option<String>,
    },
    Validation {
        /// The step's own orchestration ticket when omitted.
        #[serde(default)]
        ticket: Option<OrchestrationTicket>,
        step_id: String,
    },
    /// HS2-2CR7H3: a milestone of a target project, by registry id or title. The plan
    /// stores the id.
    Milestone {
        target_id: String,
        milestone_id: String,
        /// `members_finished` when omitted.
        #[serde(default)]
        rule: MilestoneRule,
        /// For `members_finished` only; `ci` when omitted.
        #[serde(default)]
        gates: Option<GateRequirement>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefinePlanStep {
    pub ticket: OrchestrationTicket,
    #[serde(flatten)]
    pub target: TargetTicket,
    #[serde(default)]
    pub prerequisites: Vec<PrerequisiteRequest>,
    /// HS2-2FG91X: resources the session working the step must hold.
    #[serde(default)]
    pub resources: Vec<ResourceNeed>,
    /// HS2-HCW7MD: the AI tool preferred for the work, by plugin id. A preference the
    /// scheduler tries first (HS2-TH53NN).
    #[serde(default)]
    pub tool: Option<String>,
    /// HS2-TH53NN: the model preferred for the work. A preference.
    #[serde(default)]
    pub model: Option<String>,
    /// HS2-ZY4Z4G: what the target's machine must be for the work: `os`, `arch`,
    /// `tools`, `toolchains`, `min_memory_gb`, `gpu`. A requirement, not a preference.
    #[serde(default)]
    pub requirements: StepRequirements,
    /// HS2-YDY5HJ: the revision of the step working this ticket that the caller read
    /// (0 when none was planned). A step that changed since is refused with
    /// `plan_conflict` instead of overwritten. Omitted, the change applies to the
    /// step as it is now.
    #[serde(default)]
    pub expected_revision: Option<u32>,
    /// HS2-190RDX: define the step in this plan update's draft, not the live plan.
    #[serde(default)]
    pub plan_update: Option<String>,
}

/// HS2-YDY5HJ: move this machine's pre-sharing plan definitions into the checked-in
/// plan. `discard_local` drops local definitions that conflict with checked-in ones;
/// only a person may ask for it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MigratePlan {
    #[serde(default)]
    pub discard_local: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanStepRef {
    pub step_id: String,
    /// HS2-190RDX: the step of this plan update's draft, not of the live plan.
    #[serde(default)]
    pub plan_update: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefreshReadiness {
    /// One step's tickets; every step's when omitted.
    #[serde(default)]
    pub step_id: Option<String>,
}

/// A step's readiness with when its current level was first published.
#[derive(Debug, Clone, Serialize)]
pub struct StepView {
    #[serde(flatten)]
    pub readiness: StepReadiness,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
    /// HS2-JSF985: for a provisional step under a policy that opts in, whether the
    /// provisional rule lets it start now, on which gates, or why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speculation: Option<ProvisionalStanding>,
    /// HS2-JSF985: the work that was started on this step ahead of a pending gate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provisional: Option<ProvisionalWork>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanView {
    /// HS2-YDY5HJ: the checked-in plan's revision, when one is checked in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub steps: Vec<StepView>,
    /// How many steps stand at each level; levels with none are left out.
    pub counts: BTreeMap<&'static str, usize>,
    /// Each cycle once, as its sorted step ids.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cycles: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RefreshView {
    #[serde(flatten)]
    pub plan: PlanView,
    /// Tickets whose read could not be confirmed; they are stale until one is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<RunTarget>,
    /// HS2-2CR7H3: milestones whose read could not be confirmed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unverified_milestones: Vec<UnverifiedMilestone>,
}

/// HS2-2CR7H3: a milestone a refresh could not confirm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnverifiedMilestone {
    pub target_id: String,
    pub milestone_id: String,
}

/// One piece of work that could be started, for the scheduler (HS2-ECWG50).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReadyItem {
    pub step_id: String,
    pub ticket: RunTicket,
    pub target: RunTarget,
    /// `confirmed`, or `provisional` when it rests on a pending gate.
    pub level: ReadinessLevel,
    /// Empty for confirmed work.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<ReadinessReason>,
    /// The commits provisional work would be built on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub base_commits: Vec<String>,
    /// Unfinished steps waiting on this one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unblocks: Vec<String>,
    /// The target ticket's own priority, Up Next mark and creation time as last
    /// read. Absent when the read did not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up_next: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticket_created_at_ms: Option<u64>,
    /// HS2-QY5YRN: the target ticket's effective due date and its deadline instant, as
    /// last read. Absent when it has none or the read did not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due: Option<hotsheet_ticketing::orchestration::EffectiveDue>,
    /// When the step reached this level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready_since_ms: Option<u64>,
    /// HS2-2FG91X: resources the step itself requires. The policy may require more
    /// of its whole target.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<ResourceNeed>,
    /// HS2-JSF985: the provisional rule's answer for a provisional item, when the
    /// policy opts in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speculation: Option<ProvisionalStanding>,
    /// HS2-TH53NN: the tool and model the plan step prefers, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// HS2-ZY4Z4G: what the target's machine must be for the work.
    #[serde(skip_serializing_if = "StepRequirements::is_empty")]
    pub requirements: StepRequirements,
}

/// One audit entry of a plan change or an override.
struct Audited<'a> {
    action: &'a str,
    outcome: AuditOutcome,
    reason: Option<&'a str>,
    operation_id: Option<&'a str>,
}

/// The dispatch a guard decides about.
pub(super) struct GuardedDispatch<'a> {
    pub(super) target: &'a RunTarget,
    /// The target ticket as just read for this dispatch.
    pub(super) found: &'a Value,
    pub(super) work_focus_admitted: Option<bool>,
    pub(super) work_focus_settings_unavailable: bool,
    pub(super) operation_id: &'a str,
    pub(super) override_readiness: bool,
}

/// One read of a target ticket. `due` is the host's due-date facts (HS2-QY5YRN), kept
/// for the scheduler's `due` term; `None` when the read did not carry them, so the last
/// read's stay.
fn seen(
    ticket: &Value,
    due: Option<hotsheet_ticketing::orchestration::TicketDue>,
    work_focus_admitted: Option<bool>,
    work_focus_settings_unavailable: bool,
    now_ms: u64,
    opt_out_tag: Option<&str>,
) -> TicketSeen {
    TicketSeen {
        work_focus_admitted,
        work_focus_settings_unavailable,
        due,
        // HS2-JSF985: read only while the policy opts in to provisional work, so a
        // plan written without the opt-in is what it always was. A ticket without
        // tags carries none, so it is not opted out.
        opted_out: opt_out_tag.map(|opt_out_tag| {
            ticket
                .get("tags")
                .and_then(Value::as_array)
                .is_some_and(|tags| {
                    tags.iter()
                        .filter_map(Value::as_str)
                        .any(|tag| tag.trim().eq_ignore_ascii_case(opt_out_tag))
                })
        }),
        at_ms: now_ms,
        exists: true,
        status: text(ticket, "status").unwrap_or("unknown").into(),
        priority: text(ticket, "priority").map(Into::into),
        up_next: ticket.get("up_next").and_then(Value::as_bool),
        created_at_ms: field_ms(ticket, "created_at"),
        slug: text(ticket, "slug").map(Into::into),
    }
}

fn as_target(target: &RunTarget) -> TargetTicket {
    TargetTicket {
        target_id: target.target_id.clone(),
        connection_id: target.connection_id.clone(),
        native_id: target.native_id.clone(),
    }
}

fn named_tickets(step: &PlanStep) -> impl Iterator<Item = RunTarget> + '_ {
    step.prerequisites
        .iter()
        .filter_map(|prerequisite| match prerequisite {
            Prerequisite::Ticket {
                target_id,
                connection_id,
                native_id,
                ..
            } => Some(RunTarget {
                target_id: target_id.clone(),
                connection_id: connection_id.clone(),
                native_id: native_id.clone(),
            }),
            Prerequisite::Validation { .. } | Prerequisite::Milestone { .. } => None,
        })
        .chain([step.target.clone()])
}

/// HS2-2CR7H3: the milestones a step requires.
fn named_milestones(step: &PlanStep) -> impl Iterator<Item = MilestoneKey> + '_ {
    step.prerequisites
        .iter()
        .filter_map(Prerequisite::milestone_key)
}

/// HS2-XHQ1EH: the options of the decision note the orchestrator adds when it asks
/// to dispatch work the plan says is not ready. The first starts it.
pub const OVERRIDE_OPTIONS: [&str; 2] = ["Start anyway", "Wait until it is ready"];

impl OrchestrationRuntime {
    /// HS2-YDY5HJ: the step definitions are checked in under each orchestration
    /// project's checkout; what this machine observed and published stays in its home.
    ///
    /// HS2-EPRWB6: steps are checked in with the home site's connection ids and read
    /// back with this machine's, joined by the sources its bindings confirmed.
    pub(super) fn plan(&self) -> PlanRegistry {
        let checkouts = self.checkouts.clone();
        let runtime = self.clone();
        PlanRegistry::new(&self.home, move |owner_id| {
            let checkout = checkouts
                .describe(owner_id)
                .map_err(super::checkout_error)?;
            if checkout.id != owner_id {
                return Err(OrchestrationError::Invalid(
                    "registered checkout id required",
                ));
            }
            Ok(std::path::PathBuf::from(checkout.root))
        })
        .with_sites(move |owner_id, sites| runtime.with_bound_sources(owner_id, sites))
    }

    /// HS2-YDY5HJ: move this machine's plan definitions kept before the plan was
    /// checked in into `.hotsheet2/orchestration-plan.json`, merged by step id. It is
    /// idempotent; a conflict is refused with `plan_conflict` unless a person asks to
    /// discard the conflicting local definitions. Levels and reads stay here.
    /// HS2-F1BKQ0: the plan's state as a value, where every plan read answers
    /// `plan_conflict` or a damaged-data error: the step ids involved and whether a
    /// person's `discard_local` would resolve it, or which file is damaged. Reads only.
    pub fn readiness_health(
        &self,
        owner_id: &str,
    ) -> Result<hotsheet_ticketing::orchestration::PlanHealth, OrchestrationError> {
        self.owner(owner_id)?;
        self.plan().health(owner_id)
    }

    pub fn readiness_migrate(
        &self,
        owner_id: &str,
        request: &MigratePlan,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<hotsheet_ticketing::orchestration::PlanMigration, OrchestrationError> {
        self.owner(owner_id)?;
        if request.discard_local
            && !actor.is_some_and(|actor| actor.role == hotsheet_ticketing::actor::ActorRole::Human)
        {
            return Err(OrchestrationError::Forbidden(
                "only a person may discard local plan definitions",
            ));
        }
        let migration = self.plan().migrate(owner_id, request.discard_local, tx)?;
        if !migration.migrated.is_empty() || !migration.discarded.is_empty() {
            self.readiness_reevaluate(owner_id, tx.clock.now_ms());
        }
        Ok(migration)
    }

    pub(super) fn plan_step(
        &self,
        owner_id: &str,
        step_id: &str,
    ) -> Result<PlanStep, OrchestrationError> {
        self.plan().get(owner_id, step_id)
    }

    /// Everything evaluation reads, from this machine's records alone.
    pub(super) fn plan_facts(
        &self,
        plan: &PlanRegistry,
        owner_id: &str,
        steps: &[PlanStep],
        now_ms: u64,
        scope: Option<&MilestoneScope>,
    ) -> Result<PlanFacts, OrchestrationError> {
        // HS2-SHH7WW: a ticket reached through several sites of one project has the
        // facts of every site: reads, runs and gates are joined by project.
        let sites = plan.sites(owner_id)?;
        let runs = self.runs().list(owner_id, false)?;
        let mut facts = PlanFacts {
            sites: sites.clone(),
            speculation_held: self
                .held_milestone_tickets(owner_id)?
                .iter()
                .map(|target| sites.ticket_key(target))
                .collect(),
            ..PlanFacts::default()
        };
        let mut stored: BTreeMap<TicketKey, TicketFacts> = BTreeMap::new();
        for record in plan.tickets(owner_id)? {
            let key = sites.ticket_key(&record.target);
            let merged = match stored.remove(&key) {
                Some(known) => known.merge(record.facts),
                None => record.facts,
            };
            stored.insert(key, merged);
        }
        // HS2-2CR7H3: each milestone's last read; its members are read like named
        // tickets below, from the milestone's read and any run on them.
        for record in plan.milestones(owner_id)? {
            facts.milestones.insert(
                (record.target_id.clone(), record.milestone_id.clone()),
                record.facts,
            );
        }
        if let Some(scope) = scope {
            for (key, read) in scope.registries() {
                facts.milestones.insert(
                    key.clone(),
                    MilestoneFacts {
                        observed: Some(read.registry.clone()),
                        unreachable: None,
                    },
                );
            }
        }
        let mut members: Vec<(RunTarget, TicketFacts)> = Vec::new();
        for ((target_id, _), known) in &facts.milestones {
            if let Some(seen) = &known.observed {
                for member in &seen.members {
                    members.push((
                        RunTarget {
                            target_id: target_id.clone(),
                            connection_id: member.connection_id.clone(),
                            native_id: member.native_id.clone(),
                        },
                        TicketFacts {
                            observed: Some(TicketSeen {
                                work_focus_admitted: None,
                                work_focus_settings_unavailable: false,
                                at_ms: seen.at_ms,
                                exists: true,
                                status: member.status.clone(),
                                priority: None,
                                up_next: None,
                                created_at_ms: None,
                                opted_out: None,
                                slug: member.slug.clone(),
                                due: None,
                            }),
                            unreachable: known.unreachable.clone(),
                        },
                    ));
                }
            }
        }
        // Standing gates only: a superseded link counts for nothing (§26.13).
        let gates = self.gate_summary(owner_id, &GateFilter::default())?.gates;
        let of = |keep: &dyn Fn(&hotsheet_ticketing::orchestration::Gate) -> bool| {
            GateFacts::from(&summarize(
                gates.iter().filter(|gate| keep(gate)).cloned().collect(),
            ))
        };
        let wanted: Vec<RunTarget> = steps
            .iter()
            .flat_map(named_tickets)
            .chain(members.iter().map(|(target, _)| target.clone()))
            .collect();
        for target in wanted {
            let key = ticket_key(&target);
            if facts.tickets.contains_key(&key) {
                continue;
            }
            let mut known = stored
                .get(&sites.ticket_key(&target))
                .cloned()
                .unwrap_or_default();
            for (member, read) in &members {
                if sites.same_ticket(member, &target) {
                    known = known.merge(read.clone());
                }
            }
            let mut latest: Option<&hotsheet_ticketing::orchestration::Run> = None;
            for run in runs
                .iter()
                .filter(|run| sites.same_ticket(&run.target, &target))
            {
                // §26.9: a run's last confirmed observation and whether it is stale.
                known = known.merge(TicketFacts {
                    observed: run.observed.as_ref().map(|observed| TicketSeen {
                        work_focus_admitted: None,
                        work_focus_settings_unavailable: false,
                        at_ms: observed.at_ms,
                        exists: true,
                        status: observed.status.clone(),
                        priority: None,
                        up_next: None,
                        created_at_ms: None,
                        opted_out: None,
                        slug: None,
                        due: None,
                    }),
                    unreachable: run.unreachable.clone(),
                });
                if !run.state.is_terminal() {
                    facts.active.insert(key.clone());
                }
                if latest.is_none_or(|other| {
                    (run.created_at_ms, &run.run_id) > (other.created_at_ms, &other.run_id)
                }) {
                    latest = Some(run);
                }
            }
            if let Some(run) = latest {
                let latest = of(&|gate| gate.run_id == run.run_id);
                // HS2-08F1M8: gates about several commits are judged commit by commit,
                // so each commit's own gates are known too.
                if latest.commits.len() > 1 {
                    for commit in &latest.commits {
                        facts.commit_gates.insert(
                            (key.clone(), commit.clone()),
                            of(&|gate| {
                                gate.run_id == run.run_id
                                    && sites.same_project(&gate.target_id, &key.0)
                                    && gate.commit == *commit
                            }),
                        );
                    }
                }
                facts.gates.insert(key.clone(), latest);
            }
            facts.tickets.insert(key, known);
        }
        if let Some(scope) = scope {
            for (key, seen) in scope.members() {
                facts.tickets.insert(
                    key.clone(),
                    TicketFacts {
                        observed: Some(seen.clone()),
                        unreachable: None,
                    },
                );
            }
        }
        for step in steps {
            for prerequisite in &step.prerequisites {
                if let Prerequisite::Ticket {
                    target_id,
                    connection_id,
                    native_id,
                    commit: Some(commit),
                    ..
                } = prerequisite
                {
                    let target = RunTarget {
                        target_id: target_id.clone(),
                        connection_id: connection_id.clone(),
                        native_id: native_id.clone(),
                    };
                    let matching_runs: BTreeSet<&str> = runs
                        .iter()
                        .filter(|run| sites.same_ticket(&run.target, &target))
                        .map(|run| run.run_id.as_str())
                        .collect();
                    facts.commit_gates.insert(
                        (ticket_key(&target), commit.clone()),
                        of(&|gate| {
                            matching_runs.contains(gate.run_id.as_str())
                                && sites.same_project(&gate.target_id, target_id)
                                && gate.commit == *commit
                        }),
                    );
                }
            }
        }
        // §26.12: the latest evidence per orchestration ticket and step.
        for evidence in ValidationRegistry::new(&self.home).steps(owner_id, None, now_ms)? {
            facts.validations.insert(
                (
                    evidence.step.ticket.connection_id.clone(),
                    evidence.step.ticket.native_id.clone(),
                    evidence.step.definition.step_id.clone(),
                ),
                (evidence.state, evidence.reason),
            );
        }
        Ok(facts)
    }

    pub(super) fn plan_evaluate(
        &self,
        owner_id: &str,
        now_ms: u64,
    ) -> Result<Vec<StepView>, OrchestrationError> {
        self.plan_evaluate_in(&self.plan(), true, owner_id, now_ms)
    }

    /// HS2-190RDX: evaluate `plan`, the live plan or an update's draft. Only the live
    /// plan arms the lapse timer; a draft's levels are never published.
    fn plan_evaluate_in(
        &self,
        plan: &PlanRegistry,
        live: bool,
        owner_id: &str,
        now_ms: u64,
    ) -> Result<Vec<StepView>, OrchestrationError> {
        let records = plan.records(owner_id)?;
        let steps: Vec<PlanStep> = records.iter().map(|record| record.step.clone()).collect();
        if steps.is_empty() {
            return Ok(Vec::new());
        }
        // HS2-J7N3PQ: a level that time alone will change is published when it does.
        if live {
            self.arm_lapse_timer(owner_id, now_ms);
        }
        let facts = self.plan_facts(plan, owner_id, &steps, now_ms, None)?;
        let answers = evaluate_plan(&steps, &facts);
        // HS2-JSF985: both are empty while the policy does not opt in.
        let (mut standings, mut work) = self.provisional_annotations(owner_id, &answers, &facts)?;
        Ok(answers
            .into_iter()
            .map(|readiness| StepView {
                speculation: standings.remove(&readiness.step.step_id),
                provisional: work.remove(&readiness.step.step_id),
                since_ms: records
                    .iter()
                    .find(|record| record.step.step_id == readiness.step.step_id)
                    .and_then(|record| record.published.as_ref())
                    .filter(|published| published.level == readiness.level)
                    .map(|published| published.since_ms),
                readiness,
            })
            .collect())
    }

    /// Recompute the owner's plan and publish each level that changed as one
    /// `readiness` run event. Best effort, like every event: the operation that
    /// caused it is never failed because its consequence could not be published.
    pub(super) fn readiness_reevaluate(&self, owner_id: &str, now_ms: u64) {
        best_effort(
            "readiness_publish",
            Some(owner_id),
            None,
            self.readiness_publish(owner_id, now_ms),
        );
    }

    fn readiness_publish(&self, owner_id: &str, now_ms: u64) -> Result<(), OrchestrationError> {
        let answers = self.plan_evaluate(owner_id, now_ms)?;
        if answers.is_empty() {
            return Ok(());
        }
        let levels: Vec<(String, ReadinessLevel)> = answers
            .iter()
            .map(|view| (view.readiness.step.step_id.clone(), view.readiness.level))
            .collect();
        let changes = self.plan().publish(owner_id, &levels, now_ms)?;
        if changes.is_empty() {
            return Ok(());
        }
        let journal = RunEventJournal::new(&self.home, owner_id)?;
        for change in changes {
            let event = RunEvent {
                at_ms: now_ms,
                // A step may have no run yet, so the event is about the step itself.
                run_id: None,
                step_id: Some(change.step_id),
                kind: RunEventKind::Readiness,
                source: RunEventSource::Orchestrator,
                state: None,
                reason: Some(change.to.code().into()),
                actor_id: None,
                dedupe: Some(format!("readiness-{}", change.seq)),
                gate_id: None,
                gate_state: None,
            };
            Self::record_run_event_with(owner_id, event, |event| journal.record(event));
        }
        Ok(())
    }

    /// The readiness of one step, from this machine's records.
    pub fn readiness(
        &self,
        owner_id: &str,
        step_id: &str,
        tx: &mut Transaction<'_>,
    ) -> Result<StepView, OrchestrationError> {
        self.plan().get(owner_id, step_id)?;
        self.plan_evaluate(owner_id, tx.clock.now_ms())?
            .into_iter()
            .find(|view| view.readiness.step.step_id == step_id)
            .ok_or(OrchestrationError::Readiness(ReadinessError::StepNotFound))
    }

    /// HS2-190RDX: one step's readiness, of the live plan or an update's draft.
    pub fn readiness_of(
        &self,
        owner_id: &str,
        step: &PlanStepRef,
        tx: &mut Transaction<'_>,
    ) -> Result<StepView, OrchestrationError> {
        let Some(update) = &step.plan_update else {
            return self.readiness(owner_id, &step.step_id, tx);
        };
        let plan = self.plan_for(owner_id, Some(update))?;
        plan.get(owner_id, &step.step_id)?;
        self.plan_evaluate_in(&plan, false, owner_id, tx.clock.now_ms())?
            .into_iter()
            .find(|view| view.readiness.step.step_id == step.step_id)
            .ok_or(OrchestrationError::Readiness(ReadinessError::StepNotFound))
    }

    fn plan_view(steps: Vec<StepView>) -> PlanView {
        let mut counts = BTreeMap::new();
        let mut cycles: BTreeSet<Vec<String>> = BTreeSet::new();
        for view in &steps {
            *counts.entry(view.readiness.level.code()).or_insert(0) += 1;
            if !view.readiness.cycle.is_empty() {
                cycles.insert(view.readiness.cycle.clone());
            }
        }
        PlanView {
            revision: None,
            steps,
            counts,
            cycles: cycles.into_iter().collect(),
        }
    }

    /// Every step of the owner's plan with its level and reasons, so blocked, stale
    /// and cyclic plans are visible.
    pub fn readiness_plan(
        &self,
        owner_id: &str,
        tx: &mut Transaction<'_>,
    ) -> Result<PlanView, OrchestrationError> {
        self.readiness_plan_of(owner_id, &super::PlanQuery::default(), tx)
    }

    /// HS2-190RDX: the plan, or with `plan_update` that update's draft.
    pub fn readiness_plan_of(
        &self,
        owner_id: &str,
        query: &super::PlanQuery,
        tx: &mut Transaction<'_>,
    ) -> Result<PlanView, OrchestrationError> {
        let plan = self.plan_for(owner_id, query.plan_update.as_deref())?;
        let live = query.plan_update.is_none();
        let mut view =
            Self::plan_view(self.plan_evaluate_in(&plan, live, owner_id, tx.clock.now_ms())?);
        view.revision = plan.revision(owner_id)?;
        Ok(view)
    }

    /// The work that could be started now: confirmed items first, then provisional
    /// ones, each by step id. Only `confirmed` work is dispatched today; the
    /// provisional level is listed so a policy can allow it later (HS2-2SJPCH,
    /// HS2-JSF985). Nothing blocked, stale, cyclic, in progress or finished is listed.
    pub fn ready_work(
        &self,
        owner_id: &str,
        tx: &mut Transaction<'_>,
    ) -> Result<Vec<ReadyItem>, OrchestrationError> {
        let stored = self.plan().tickets(owner_id)?;
        let mut items: Vec<ReadyItem> = self
            .plan_evaluate(owner_id, tx.clock.now_ms())?
            .into_iter()
            .filter(|view| view.readiness.level.is_ready())
            .map(|view| {
                let speculation = view.speculation;
                let StepReadiness {
                    step,
                    level,
                    reasons,
                    base_commits,
                    unblocks,
                    ..
                } = view.readiness;
                let read = stored
                    .iter()
                    .find(|record| record.target == step.target)
                    .and_then(|record| record.facts.observed.as_ref());
                ReadyItem {
                    step_id: step.step_id,
                    tool: step.tool,
                    model: step.model,
                    requirements: step.requirements,
                    ticket: step.ticket,
                    resources: step.resources,
                    priority: read.and_then(|seen| seen.priority.clone()),
                    up_next: read.and_then(|seen| seen.up_next),
                    ticket_created_at_ms: read.and_then(|seen| seen.created_at_ms),
                    due: read
                        .and_then(|seen| seen.due.as_ref())
                        .and_then(hotsheet_ticketing::orchestration::TicketDue::effective),
                    target: step.target,
                    level,
                    reasons,
                    base_commits,
                    unblocks,
                    ready_since_ms: view.since_ms,
                    speculation,
                }
            })
            .collect();
        items.sort_by(|a, b| (a.level, &a.step_id).cmp(&(b.level, &b.step_id)));
        Ok(items)
    }

    fn readiness_audit(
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
                reason: entry.reason.map(Into::into),
                permission_id: None,
                requested_by: None,
            },
        )
    }

    /// Plan a step: one orchestration ticket's work on one exact target ticket, with
    /// what must hold first. Every ticket named is read through the gate
    /// (`tickets_read`), so the plan stores canonical ids and starts from confirmed
    /// state; a ticket that cannot be read is not planned.
    pub fn readiness_define(
        &self,
        owner_id: &str,
        request: DefinePlanStep,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<StepView, OrchestrationError> {
        // HS2-2FG91X: a malformed requirement is refused before any target is read.
        validate_needs(&request.resources, MAX_STEP_RESOURCES)?;
        if let Some(tool) = &request.tool {
            identifier(tool, "bounded tool id required")?;
        }
        if let Some(model) = &request.model {
            hotsheet_ticketing::orchestration::validate_model_name(model)?;
        }
        // HS2-ZY4Z4G: stored in canonical form, so two spellings are one definition.
        let requirements = request.requirements.clone().normalized()?;
        // HS2-190RDX: an update's draft, or the live plan.
        let plan = self.plan_for(owner_id, request.plan_update.as_deref())?;
        let live = request.plan_update.is_none();
        let (_, source_id, source_connection) =
            self.orchestration_store(owner_id, &request.ticket)?;
        let ticket = RunTicket {
            connection_id: source_connection,
            native_id: source_id.to_string(),
        };
        let mut wanted = vec![request.target.clone()];
        for prerequisite in &request.prerequisites {
            if let PrerequisiteRequest::Ticket {
                target_id,
                connection_id,
                native_id,
                ..
            } = prerequisite
            {
                wanted.push(TargetTicket {
                    target_id: target_id.clone(),
                    connection_id: connection_id.clone(),
                    native_id: native_id.clone(),
                });
            }
        }
        for target in &wanted {
            identifier(&target.connection_id, "bounded connection id required")?;
            native(&target.native_id)?;
        }
        // HS2-2CR7H3: a malformed milestone prerequisite is refused before any read.
        for prerequisite in &request.prerequisites {
            if let PrerequisiteRequest::Milestone {
                milestone_id,
                rule,
                gates,
                ..
            } = prerequisite
            {
                validate_milestone_request(milestone_id, *rule, *gates)?;
            }
        }
        let opt_out_tag = self.opt_out_tag(owner_id);
        // One gate answer per target project, however many of its tickets are named.
        let mut gates: Vec<(TargetRef, Authorized)> = Vec::new();
        let mut read: Vec<(RunTarget, TicketSeen)> = Vec::new();
        let mut wake = false;
        let outcome = (|| {
            for target in &wanted {
                if !gates
                    .iter()
                    .any(|(reference, _)| reference.target_id == target.target_id)
                {
                    let reference = Self::target_ref(owner_id, &target.target_id)?;
                    let authorized = self.authorize(
                        &reference,
                        actor,
                        ActionRequest::new(TargetAction::TicketsRead),
                        tx,
                    )?;
                    gates.push((reference, authorized));
                }
                let authorized = gates
                    .iter()
                    .find(|(reference, _)| reference.target_id == target.target_id)
                    .map(|(_, authorized)| authorized)
                    .ok_or(OrchestrationError::Corrupt)?;
                let hosted = self.read_authorized_hosted(authorized, target, tx)?;
                let found = &hosted.ticket;
                read.push((
                    RunTarget {
                        target_id: target.target_id.clone(),
                        connection_id: target.connection_id.clone(),
                        native_id: text(found, "native_id")
                            .unwrap_or(&target.native_id)
                            .to_owned(),
                    },
                    seen(
                        found,
                        hosted.due.clone(),
                        hosted.work_focus_admitted,
                        hosted.work_focus_settings_unavailable,
                        tx.clock.now_ms(),
                        opt_out_tag.as_deref(),
                    ),
                ));
            }
            // HS2-2CR7H3: each milestone named is read through its target's gate too, so
            // the plan stores its registry id and starts from its confirmed members.
            let mut milestones: Vec<(MilestoneKey, MilestoneSeen)> = Vec::new();
            for prerequisite in &request.prerequisites {
                let PrerequisiteRequest::Milestone {
                    target_id,
                    milestone_id,
                    ..
                } = prerequisite
                else {
                    continue;
                };
                if !gates
                    .iter()
                    .any(|(reference, _)| reference.target_id == *target_id)
                {
                    let reference = Self::target_ref(owner_id, target_id)?;
                    let authorized = self.authorize(
                        &reference,
                        actor,
                        ActionRequest::new(TargetAction::TicketsRead),
                        tx,
                    )?;
                    gates.push((reference, authorized));
                }
                let authorized = gates
                    .iter()
                    .find(|(reference, _)| reference.target_id == *target_id)
                    .map(|(_, authorized)| authorized)
                    .ok_or(OrchestrationError::Corrupt)?;
                let (canonical_id, observed) =
                    self.read_milestone_authorized(authorized, milestone_id, tx)?;
                milestones.push(((target_id.clone(), canonical_id), observed));
            }
            let mut read_milestones = milestones.iter().map(|(key, _)| key.clone());
            let mut canonical = read.iter().map(|(target, _)| target.clone());
            let target = canonical.next().ok_or(OrchestrationError::Corrupt)?;
            if read
                .first()
                .is_some_and(|(_, seen)| seen.work_focus_admitted == Some(false))
                && !actor
                    .is_some_and(|actor| actor.role == hotsheet_ticketing::actor::ActorRole::Human)
                && plan.find_target(owner_id, &target)?.is_none()
            {
                return Err(OrchestrationError::Readiness(
                    ReadinessError::OutsideFocusedMilestones,
                ));
            }
            let prerequisites = request
                .prerequisites
                .iter()
                .map(|prerequisite| {
                    Ok(match prerequisite {
                        PrerequisiteRequest::Ticket { gates, commit, .. } => {
                            let named = canonical.next().ok_or(OrchestrationError::Corrupt)?;
                            Prerequisite::Ticket {
                                target_id: named.target_id,
                                connection_id: named.connection_id,
                                native_id: named.native_id,
                                gates: *gates,
                                commit: commit.as_ref().map(|sha| sha.to_ascii_lowercase()),
                            }
                        }
                        PrerequisiteRequest::Validation {
                            ticket: other,
                            step_id,
                        } => Prerequisite::Validation {
                            ticket: match other {
                                None => ticket.clone(),
                                Some(other) => {
                                    let (_, id, connection_id) =
                                        self.orchestration_store(owner_id, other)?;
                                    RunTicket {
                                        connection_id,
                                        native_id: id.to_string(),
                                    }
                                }
                            },
                            step_id: step_id.clone(),
                        },
                        PrerequisiteRequest::Milestone { rule, gates, .. } => {
                            let (target_id, milestone_id) =
                                read_milestones.next().ok_or(OrchestrationError::Corrupt)?;
                            Prerequisite::Milestone {
                                target_id,
                                milestone_id,
                                rule: *rule,
                                gates: match rule {
                                    MilestoneRule::MembersFinished => {
                                        Some(gates.unwrap_or_default())
                                    }
                                    MilestoneRule::Closed => None,
                                },
                            }
                        }
                    })
                })
                .collect::<Result<Vec<_>, OrchestrationError>>()?;
            // HS2-E7HR4R: the step and the reads just made are one write, so no
            // concurrent evaluation sees the step before its tickets are observed.
            let observed = read
                .iter()
                .map(|(target, seen)| {
                    (
                        target.clone(),
                        TicketUpdate {
                            observed: Some(seen.clone()),
                            unreachable: Some(None),
                        },
                    )
                })
                .collect();
            let now_ms = tx.clock.now_ms();
            let milestone_reads = milestones
                .into_iter()
                .map(|(key, observed)| {
                    (
                        key,
                        MilestoneUpdate {
                            observed: Some(MilestoneSeen {
                                at_ms: now_ms,
                                ..observed
                            }),
                            unreachable: Some(None),
                        },
                    )
                })
                .collect();
            let (step, changed) = plan.define_observed_with(
                owner_id,
                NewPlanStep {
                    ticket: ticket.clone(),
                    target,
                    prerequisites,
                    resources: request.resources.clone(),
                    tool: request.tool.clone(),
                    model: request.model.clone(),
                    requirements: requirements.clone(),
                },
                request.expected_revision,
                (observed, milestone_reads),
                actor.and_then(|actor| actor.id.clone()),
                tx,
            )?;
            if changed {
                // HS2-2FG91X: a changed requirement moves no level, so no readiness
                // event would tell a running scheduler to look again. The wake is
                // given below, after the levels are published (HS2-1JFVCJ).
                wake = true;
                self.readiness_audit(
                    owner_id,
                    &step.target.target_id,
                    actor,
                    Audited {
                        action: "readiness_define",
                        outcome: AuditOutcome::Changed,
                        reason: None,
                        operation_id: None,
                    },
                    tx,
                )?;
            }
            Ok(step)
        })();
        for (reference, authorized) in &gates {
            self.finish(reference, authorized, &outcome, tx)?;
        }
        let step = outcome?;
        if !live {
            // A draft publishes nothing and wakes no one: the live plan is unchanged.
            return self
                .plan_evaluate_in(&plan, false, owner_id, tx.clock.now_ms())?
                .into_iter()
                .find(|view| view.readiness.step.step_id == step.step_id)
                .ok_or(OrchestrationError::Readiness(ReadinessError::StepNotFound));
        }
        let published = self.readiness_publish(owner_id, tx.clock.now_ms());
        self.provisional_milestone_follow(owner_id, None, tx);
        // HS2-1JFVCJ: wake a running scheduler only once the step's readiness event is
        // in the run event stream. Woken first, its pass read the new step from the
        // plan as a `signal` before the event existed, and the `event` pass the event
        // then caused decided the same and was not logged.
        if wake {
            self.scheduler_wake(owner_id);
        }
        published?;
        self.readiness(owner_id, &step.step_id, tx)
    }

    /// Withdraw a step from the plan. Only the checked-in plan and this machine's
    /// records change (HS2-YDY5HJ), so it works while a target is unbound or
    /// unreachable; it needs an identified actor and is audited.
    pub fn readiness_remove(
        &self,
        owner_id: &str,
        request: &PlanStepRef,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<PlanStep, OrchestrationError> {
        if actor.and_then(|actor| actor.id.as_ref()).is_none() {
            return Err(OrchestrationError::Invalid(
                "an identified actor is required to change the plan",
            ));
        }
        // HS2-YFPZFP: the step's work is withdrawn with it. Its unfinished scheduler
        // runs are cancelled first, as the remover. A cancel only reduces activity, so
        // the gate never asks or refuses it on policy grounds (HS2-XHQ1EH); any other
        // error leaves the plan as it was. A target that cannot be told keeps the run
        // `cancel_requested`, as any cancel does, and the removal goes on.
        if let Some(update) = &request.plan_update {
            // HS2-190RDX: only the draft changes; the swap withdraws the work.
            let plan = self.plan_for(owner_id, Some(update))?;
            let step = plan.remove(owner_id, &request.step_id, tx)?;
            self.readiness_audit(
                owner_id,
                &step.target.target_id,
                actor,
                Audited {
                    action: "readiness_remove",
                    outcome: AuditOutcome::Changed,
                    reason: Some("plan_update_draft"),
                    operation_id: Some(update),
                },
                tx,
            )?;
            return Ok(step);
        }
        let planned = self.plan().get(owner_id, &request.step_id)?;
        for run in self.run_list(owner_id, false)?.into_iter().filter(|run| {
            !run.state.is_terminal()
                && super::session_executor::scheduled_run_of(run, &planned.step_id)
        }) {
            match self.run_cancel_as(owner_id, &run.run_id, STEP_REMOVED_RUN, actor, tx) {
                // It finished in between: nothing is left to withdraw.
                Ok(_)
                | Err(OrchestrationError::Run(
                    hotsheet_ticketing::orchestration::RunError::NotActive,
                )) => {}
                Err(error) => return Err(error),
            }
        }
        let step = self.plan().remove(owner_id, &request.step_id, tx)?;
        self.readiness_audit(
            owner_id,
            &step.target.target_id,
            actor,
            Audited {
                action: "readiness_remove",
                outcome: AuditOutcome::Changed,
                reason: None,
                operation_id: None,
            },
            tx,
        )?;
        self.readiness_withdrawn(owner_id, &step.step_id, tx.clock.now_ms());
        self.readiness_reevaluate(owner_id, tx.clock.now_ms());
        self.provisional_milestone_follow(owner_id, None, tx);
        Ok(step)
    }

    /// HS2-SQS266: publish a step's removal as its last `readiness` event, reason
    /// `removed`. The remaining steps' levels need not move, and an emptied plan
    /// publishes nothing at all, so without it no follower (the scheduling loop
    /// above all) would learn of the removal. Best effort, like every event. A step
    /// id is never reused, so the event's dedupe key names one removal.
    pub(super) fn readiness_withdrawn(&self, owner_id: &str, step_id: &str, now_ms: u64) {
        self.record_run_event(
            owner_id,
            RunEvent {
                at_ms: now_ms,
                run_id: None,
                step_id: Some(step_id.into()),
                kind: RunEventKind::Readiness,
                source: RunEventSource::Orchestrator,
                state: None,
                reason: Some(STEP_REMOVED.into()),
                actor_id: None,
                dedupe: Some(format!("removed-{step_id}")),
                gate_id: None,
                gate_state: None,
            },
        );
    }

    /// Read again every ticket a step (or the whole plan) names, through the gate as
    /// `tickets_read`. A ticket that cannot be confirmed is recorded as unreachable
    /// and listed under `unverified`; its last read stays, as stale. This is the
    /// explicit way to confirm a prerequisite no run follows.
    pub fn readiness_refresh(
        &self,
        owner_id: &str,
        request: &RefreshReadiness,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<RefreshView, OrchestrationError> {
        let steps: Vec<PlanStep> = match &request.step_id {
            Some(step_id) => vec![self.plan().get(owner_id, step_id)?],
            None => self
                .plan()
                .records(owner_id)?
                .into_iter()
                .map(|record| record.step)
                .collect(),
        };
        let tickets: Vec<RunTarget> = steps.iter().flat_map(named_tickets).collect();
        let unverified = self.refresh_tickets(owner_id, tickets, actor, true, tx)?;
        // HS2-2CR7H3: and every milestone they require, with its membership.
        let milestones: Vec<MilestoneKey> = steps.iter().flat_map(named_milestones).collect();
        let unverified_milestones = self
            .refresh_milestones(owner_id, milestones, actor, true, tx)?
            .into_iter()
            .map(|(target_id, milestone_id)| UnverifiedMilestone {
                target_id,
                milestone_id,
            })
            .collect();
        self.readiness_publish(owner_id, tx.clock.now_ms())?;
        let mut plan = self.plan_evaluate(owner_id, tx.clock.now_ms())?;
        if let Some(step_id) = &request.step_id {
            plan.retain(|view| view.readiness.step.step_id == *step_id);
        }
        Ok(RefreshView {
            plan: Self::plan_view(plan),
            unverified,
            unverified_milestones,
        })
    }

    /// Read these target tickets through the gate, one gate pass per target, and fold
    /// what each says into the plan's ticket facts. Returns the tickets that could not
    /// be confirmed. With `mark_unverified` a ticket that could not be read is recorded
    /// as unreachable (an explicit refresh); without it (HS2-TMA4YA, the follower's
    /// opportunistic read) a failed read changes nothing. Publishing the levels this
    /// changes is the caller's.
    pub(super) fn refresh_tickets(
        &self,
        owner_id: &str,
        tickets: Vec<RunTarget>,
        actor: Option<&MutationActor>,
        mark_unverified: bool,
        tx: &mut Transaction<'_>,
    ) -> Result<Vec<RunTarget>, OrchestrationError> {
        let mut by_target: BTreeMap<String, Vec<RunTarget>> = BTreeMap::new();
        for target in tickets {
            let tickets = by_target.entry(target.target_id.clone()).or_default();
            if !tickets.contains(&target) {
                tickets.push(target);
            }
        }
        let mut unverified = Vec::new();
        let opt_out_tag = self.opt_out_tag(owner_id);
        for (target_id, tickets) in by_target {
            let reference = Self::target_ref(owner_id, &target_id)?;
            let authorized = self.authorize(
                &reference,
                actor,
                ActionRequest::new(TargetAction::TicketsRead),
                tx,
            );
            let mut failed = None;
            for target in tickets {
                let update =
                    match authorized
                        .as_ref()
                        .map_err(|error| error.code())
                        .and_then(|authorized| {
                            match self.read_authorized_hosted(authorized, &as_target(&target), tx) {
                                Ok(found) => Ok(Some(found)),
                                // The target answered: it has no such ticket.
                                Err(OrchestrationError::TargetOperation(
                                    TargetOpError::NotFound,
                                )) => Ok(None),
                                Err(error) => Err(error.code()),
                            }
                        }) {
                        Ok(found) => TicketUpdate {
                            observed: Some(match found {
                                Some(found) => seen(
                                    &found.ticket,
                                    found.due,
                                    found.work_focus_admitted,
                                    found.work_focus_settings_unavailable,
                                    tx.clock.now_ms(),
                                    opt_out_tag.as_deref(),
                                ),
                                None => TicketSeen {
                                    work_focus_admitted: None,
                                    work_focus_settings_unavailable: false,
                                    at_ms: tx.clock.now_ms(),
                                    exists: false,
                                    status: String::new(),
                                    priority: None,
                                    up_next: None,
                                    created_at_ms: None,
                                    opted_out: None,
                                    slug: None,
                                    due: None,
                                },
                            }),
                            unreachable: Some(None),
                        },
                        Err(code) => {
                            failed = Some(code);
                            unverified.push(target.clone());
                            TicketUpdate {
                                observed: None,
                                unreachable: Some(Some(RunUnreachable {
                                    since_ms: tx.clock.now_ms(),
                                    reason: code.into(),
                                })),
                            }
                        }
                    };
                if !mark_unverified && update.observed.is_none() {
                    continue;
                }
                self.plan().observe(owner_id, &target, update)?;
            }
            if let Ok(authorized) = &authorized {
                self.record_outcome(&reference, authorized, failed.is_none(), failed, tx)?;
            }
        }
        Ok(unverified)
    }

    /// HS2-TMA4YA: owning checkouts with an unfinished plan step naming a ticket, so a
    /// starting server follows those tickets again.
    pub fn plan_owners(&self) -> Vec<String> {
        self.checkouts
            .list()
            .unwrap_or_default()
            .into_iter()
            .map(|checkout| checkout.id)
            .filter(|owner| !self.planned_targets(owner).is_empty())
            .collect()
    }

    /// HS2-TMA4YA: the targets whose tickets an unfinished plan step names, which a
    /// server follows on their change feed.
    pub fn planned_targets(&self, owner_id: &str) -> Vec<String> {
        let mut targets: Vec<String> = self
            .plan()
            .records(owner_id)
            .unwrap_or_default()
            .into_iter()
            .filter(|record| {
                record
                    .published
                    .as_ref()
                    .is_none_or(|published| published.level != ReadinessLevel::Finished)
            })
            .flat_map(|record| {
                named_tickets(&record.step)
                    .map(|ticket| ticket.target_id)
                    .chain(named_milestones(&record.step).map(|key| key.0))
                    .collect::<Vec<_>>()
            })
            .collect();
        targets.extend(self.milestone_watch_targets(owner_id).into_keys());
        targets.sort();
        targets.dedup();
        targets
    }

    /// HS2-TMA4YA: the tickets on one target that an unfinished plan step names (its
    /// prerequisites and its own target ticket), with the actor who last defined a
    /// step naming them. A finished step names nothing any more.
    pub(super) fn plan_tickets(
        &self,
        owner_id: &str,
        target_id: &str,
    ) -> (Vec<RunTarget>, Option<String>) {
        let records = self.plan().records(owner_id).unwrap_or_default();
        let mut tickets: Vec<RunTarget> = Vec::new();
        let mut actor = None;
        for record in records {
            if record
                .published
                .as_ref()
                .is_some_and(|published| published.level == ReadinessLevel::Finished)
            {
                continue;
            }
            for ticket in named_tickets(&record.step) {
                if ticket.target_id == target_id && !tickets.contains(&ticket) {
                    if actor.is_none() {
                        actor.clone_from(&record.step.updated_by);
                    }
                    tickets.push(ticket);
                }
            }
        }
        (tickets, actor)
    }

    /// HS2-2CR7H3: the milestones on one target that an unfinished plan step requires,
    /// with the actor who last defined a step requiring them. A target follower reads
    /// them again when the target's registry or any of its tickets changes.
    pub(super) fn plan_milestones(
        &self,
        owner_id: &str,
        target_id: &str,
    ) -> (Vec<MilestoneKey>, Option<String>) {
        let records = self.plan().records(owner_id).unwrap_or_default();
        let mut milestones: Vec<MilestoneKey> = Vec::new();
        let mut actor = None;
        for record in records {
            if record
                .published
                .as_ref()
                .is_some_and(|published| published.level == ReadinessLevel::Finished)
            {
                continue;
            }
            for key in named_milestones(&record.step) {
                if key.0 == target_id && !milestones.contains(&key) {
                    if actor.is_none() {
                        actor.clone_from(&record.step.updated_by);
                    }
                    milestones.push(key);
                }
            }
        }
        (milestones, actor)
    }

    /// The dispatch guard: work on a planned target ticket starts only at the
    /// confirmed level. A ticket no step names is not planned and is not gated. The
    /// freshly read target ticket becomes the step's own confirmed state first.
    ///
    /// HS2-XHQ1EH: with `override_readiness`, a person's own override is their
    /// decision and goes ahead. When the orchestrator itself (an AI session or the
    /// scheduling loop) asks for one, it is a judgment call: a `FEEDBACK NEEDED` note
    /// with `CHOICE` options goes on the orchestration ticket and the dispatch waits
    /// (`decision_required`) until a person's response chooses. The override and its
    /// use are audited and noted on the orchestration ticket by identifiers only.
    ///
    /// `Ok(Some(id))` names an Allow Once answer for building ahead, to use once the
    /// run is recorded.
    pub(super) fn readiness_guard(
        &self,
        owner_id: &str,
        dispatch: &GuardedDispatch<'_>,
        authorized: &Authorized,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<Option<String>, OrchestrationError> {
        let GuardedDispatch {
            target,
            found,
            work_focus_admitted,
            work_focus_settings_unavailable,
            operation_id,
            override_readiness,
        } = *dispatch;
        let Some(step) = self.plan().find_target(owner_id, target)? else {
            if work_focus_settings_unavailable {
                return Err(OrchestrationError::Readiness(
                    ReadinessError::OutsideFocusedMilestones,
                ));
            }
            return Ok(None);
        };
        // Repeating an admitted dispatch continues that decision (§26.9); an override
        // was used once and is not asked for again.
        if self
            .runs()
            .list(owner_id, false)?
            .iter()
            .any(|run| run.operation_id == operation_id)
        {
            return Ok(None);
        }
        self.guard_milestone_operation(owner_id, &step.step_id, operation_id)?;
        let now_ms = tx.clock.now_ms();
        self.plan().observe(
            owner_id,
            target,
            TicketUpdate {
                observed: Some(seen(
                    found,
                    None,
                    work_focus_admitted,
                    work_focus_settings_unavailable,
                    now_ms,
                    self.opt_out_tag(owner_id).as_deref(),
                )),
                unreachable: Some(None),
            },
        )?;
        self.readiness_reevaluate(owner_id, now_ms);
        let view = self.readiness(owner_id, &step.step_id, tx)?;
        if work_focus_settings_unavailable
            && (override_readiness || view.readiness.level != ReadinessLevel::Provisional)
        {
            return Err(OrchestrationError::Readiness(
                ReadinessError::OutsideFocusedMilestones,
            ));
        }
        let Some(refusal) = view.readiness.level.refusal() else {
            if view.readiness.level == ReadinessLevel::Confirmed {
                self.record_milestone_replacement(owner_id, &step, operation_id, actor, tx)?;
            }
            return Ok(None);
        };
        if !override_readiness {
            // HS2-JSF985: a provisional step is the policy's decision. Without its
            // opt-in this answers the refusal it always did.
            if view.readiness.level == ReadinessLevel::Provisional {
                return self.provisional_admit(owner_id, &step, dispatch, authorized, actor, tx);
            }
            return Err(OrchestrationError::Readiness(refusal));
        }
        let reference = Self::target_ref(owner_id, &target.target_id)?;
        let level = view.readiness.level.code();
        let audit = |outcome, reason: &str, tx: &mut Transaction<'_>| {
            self.readiness_audit(
                owner_id,
                &target.target_id,
                actor,
                Audited {
                    action: "readiness_override",
                    outcome,
                    reason: Some(reason),
                    operation_id: Some(operation_id),
                },
                tx,
            )
        };
        // A person who asks to start anyway has decided; nothing asks again.
        let decided_by = if access::is_person(actor) {
            format!(
                "by `{}`",
                actor
                    .and_then(|actor| actor.id.as_deref())
                    .unwrap_or("a person")
            )
        } else {
            match self.judgment(
                owner_id,
                &super::decisions::Judgment {
                    kind: "readiness_override",
                    target: &reference,
                    operation_id,
                    ticket: &step.ticket,
                    context: format!(
                        "The orchestrator wants to dispatch plan step `{}` in target `{}` \
                         while it is `{level}` (operation `{operation_id}`).",
                        step.step_id, target.target_id
                    ),
                    question: format!("Should plan step `{}` start now?", step.step_id),
                    options: &OVERRIDE_OPTIONS,
                },
                actor,
                tx,
            )? {
                super::decisions::Decided::Chosen { option: 0, note_id } => {
                    format!("by a person's response to decision note `{note_id}`")
                }
                super::decisions::Decided::Chosen { .. } => {
                    audit(AuditOutcome::Denied, "decision_wait", tx)?;
                    return Err(OrchestrationError::Readiness(
                        ReadinessError::OverrideDenied,
                    ));
                }
                super::decisions::Decided::Waiting { note_id } => {
                    audit(AuditOutcome::Denied, "decision_required", tx)?;
                    return Err(OrchestrationError::DecisionRequired { note_id });
                }
            }
        };
        // The level that was overridden is the audit reason.
        audit(AuditOutcome::Allowed, level, tx)?;
        let ticket = OrchestrationTicket {
            connection_id: step.ticket.connection_id.clone(),
            native_id: step.ticket.native_id.clone(),
        };
        // The audit entry above is the record. This note helps readers of the ticket.
        self.record_best_effort_ticket_note(
            owner_id,
            &ticket,
            "readiness_override",
            NoteKind::Activity,
            format!(
                "Readiness override: plan step `{}` was `{level}` and is dispatched \
                 anyway under operation `{operation_id}`, decided {decided_by}.",
                step.step_id,
            ),
            tx,
        );
        Ok(None)
    }
}

impl OrchestrationRuntime {
    /// HS2-061YTB: the requirement guard of a manual dispatch. Work on a planned
    /// target ticket whose step names requirements (§26.15) starts only on a machine
    /// that meets every one: the target's capacity snapshot is read through the gate
    /// (an observation, which never asks), and a machine that misses one, or did not
    /// report it, refuses the dispatch with `requirement_unmet` or
    /// `requirement_unknown` naming the requirement. A ticket no step names, a step
    /// without requirements, a repeat of an admitted dispatch and a dispatch the
    /// scheduler already placed against the same snapshot (`checked`) are not read.
    ///
    /// With `override_requirements` a person's own override goes ahead; the
    /// orchestrator's (an AI session or the scheduling loop) is a judgment call on
    /// the orchestration ticket, as for `override_readiness`. The override is audited.
    pub(super) fn requirement_guard(
        &self,
        owner_id: &str,
        dispatch: &RequirementDispatch<'_>,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<(), OrchestrationError> {
        let RequirementDispatch {
            target,
            operation_id,
            override_requirements,
            checked,
        } = *dispatch;
        if checked {
            return Ok(());
        }
        let Some(step) = self.plan().find_target(owner_id, target)? else {
            return Ok(());
        };
        if step.requirements.is_empty()
            || self
                .runs()
                .list(owner_id, false)?
                .iter()
                .any(|run| run.operation_id == operation_id)
        {
            return Ok(());
        }
        let reference = Self::target_ref(owner_id, &target.target_id)?;
        let snapshot = self.target_capacity(&reference, &[], actor, tx)?;
        let Some(miss) =
            hotsheet_ticketing::orchestration::requirement_misses(&step.requirements, &snapshot)
                .into_iter()
                .next()
        else {
            return Ok(());
        };
        let refused = OrchestrationError::Requirement {
            state: miss.state,
            requirement: miss.requirement.clone(),
        };
        if !override_requirements {
            return Err(refused);
        }
        let code = refused.code();
        let audit = |outcome, reason: &str, tx: &mut Transaction<'_>| {
            self.readiness_audit(
                owner_id,
                &target.target_id,
                actor,
                Audited {
                    action: "requirement_override",
                    outcome,
                    reason: Some(reason),
                    operation_id: Some(operation_id),
                },
                tx,
            )
        };
        if !access::is_person(actor) {
            match self.judgment(
                owner_id,
                &super::decisions::Judgment {
                    kind: "requirement_override",
                    target: &reference,
                    operation_id,
                    ticket: &step.ticket,
                    context: format!(
                        "The orchestrator wants to dispatch plan step `{}` to target `{}`, \
                         whose machine misses its requirement `{}` ({code}, operation \
                         `{operation_id}`).",
                        step.step_id, target.target_id, miss.requirement
                    ),
                    question: format!(
                        "Should plan step `{}` start on target `{}` anyway?",
                        step.step_id, target.target_id
                    ),
                    options: &OVERRIDE_OPTIONS,
                },
                actor,
                tx,
            )? {
                super::decisions::Decided::Chosen { option: 0, .. } => {}
                super::decisions::Decided::Chosen { .. } => {
                    audit(AuditOutcome::Denied, "decision_wait", tx)?;
                    return Err(refused);
                }
                super::decisions::Decided::Waiting { note_id } => {
                    audit(AuditOutcome::Denied, "decision_required", tx)?;
                    return Err(OrchestrationError::DecisionRequired { note_id });
                }
            }
        }
        // What was overridden is the audit reason.
        audit(AuditOutcome::Allowed, code, tx)
    }
}

/// HS2-061YTB: the dispatch a requirement guard decides about.
pub(super) struct RequirementDispatch<'a> {
    pub(super) target: &'a RunTarget,
    pub(super) operation_id: &'a str,
    pub(super) override_requirements: bool,
    /// The scheduler placed it against the same machine's snapshot just now.
    pub(super) checked: bool,
}
