//! HS2-42TARA: prerequisites between orchestration steps and qualified target
//! tickets, and the readiness computed from them.
//!
//! A plan step is one orchestration ticket's work on one exact target ticket. Its
//! prerequisites name other qualified target tickets (with the gates that must be
//! green) and validation steps. Nothing here rewrites or reads a provider's own
//! dependency fields: an edge exists because a step's prerequisite names the ticket
//! another step works. Evaluation is a pure function over typed facts the runtime
//! gathered from this machine's records.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::contract::{valid_identifier, valid_token};
use super::reconcile::ticket_finished;
use super::shared_plan::{
    PlanHold, SharedPlan, SharedPlanStore, SharedStep, held_plan_steps, merge_steps,
    retire_plan_holds,
};
use super::storage::{Storage, decode};
use super::*;

/// Steps one owning checkout may plan.
pub const MAX_PLAN_STEPS: usize = 256;
pub const MAX_STEP_PLAN_PREREQUISITES: usize = 16;
/// HS2-2CR7H3: the most members a `milestone` prerequisite reads, keeping reads bounded.
/// A milestone with more is `blocked` (`milestone_too_large`).
pub const MAX_MILESTONE_MEMBERS: usize = 256;
const MAX_PLAN_BYTES: usize = 8 * 1024 * 1024;
const MAX_NATIVE_ID_BYTES: usize = 256;

/// Which gates of a prerequisite ticket must be green.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum GateRequirement {
    /// The ticket being confirmed finished is enough.
    None,
    /// Every standing CI gate passed. The default.
    #[default]
    Ci,
    /// CI passed and the requested deployment passed.
    Deployment,
    /// HS2-GD3NNK: CI passed and the requested code review was approved. A review that
    /// is requested or has changes requested blocks, and is never built ahead on.
    Review,
}

impl GateRequirement {
    pub fn code(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Ci => "ci",
            Self::Deployment => "deployment",
            Self::Review => "review",
        }
    }
}

/// Something that must be true before a step's work is dispatched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Prerequisite {
    /// A qualified target ticket is confirmed finished and its gates are green. The
    /// gates are those of the latest run on that ticket, or of `commit` when named.
    Ticket {
        target_id: String,
        connection_id: String,
        native_id: String,
        #[serde(default)]
        gates: GateRequirement,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
    },
    /// The latest evidence of a validation step (§26.12) is `passed`.
    Validation { ticket: RunTicket, step_id: String },
    /// HS2-2CR7H3 (docs/38 §38.8): a milestone of a target project's registry. Under
    /// `members_finished` (the default) every member is confirmed finished with `gates`
    /// green and there is at least one; under `closed` the registry says closed as
    /// completed. `gates` is stored for `members_finished` only.
    Milestone {
        target_id: String,
        milestone_id: String,
        #[serde(default)]
        rule: MilestoneRule,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gates: Option<GateRequirement>,
    },
}

/// HS2-2CR7H3: when a `milestone` prerequisite holds. Chosen per step (maintainer answer
/// on HS2-8T71YW).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MilestoneRule {
    /// Every member confirmed finished with its gates green; an empty milestone never
    /// holds. The milestone's own open or closed state does not matter.
    #[default]
    MembersFinished,
    /// The milestone's registry state is closed as completed, whatever its members are.
    Closed,
}

impl MilestoneRule {
    pub fn code(self) -> &'static str {
        match self {
            Self::MembersFinished => "members_finished",
            Self::Closed => "closed",
        }
    }
}

/// Validate how a caller names a milestone before reading the target's registry.
pub fn validate_milestone_request(
    milestone_id: &str,
    rule: MilestoneRule,
    gates: Option<GateRequirement>,
) -> Result<(), OrchestrationError> {
    if milestone_id.trim().is_empty() || milestone_id.len() > 256 {
        return Err(OrchestrationError::Invalid(
            "milestone id or title required",
        ));
    }
    if rule == MilestoneRule::Closed && gates.is_some() {
        return Err(OrchestrationError::Invalid(
            "gates apply to the members_finished milestone rule only",
        ));
    }
    Ok(())
}

/// `(target_id, milestone_id)`: a milestone qualified by the target project whose
/// registry names it.
pub type MilestoneKey = (String, String);

/// HS2-2CR7H3: one member of a milestone as of the milestone's read. Codes and
/// identifiers only.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MilestoneMemberSeen {
    pub connection_id: String,
    pub native_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
}

/// HS2-2CR7H3: a target milestone as of one successful read of its project's registry
/// and members. Codes and identifiers only, besides the title and due date the
/// inspector words it with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MilestoneSeen {
    pub at_ms: u64,
    /// The registry state: `open`, `closed`, `conflicted` or `unknown` (the registry
    /// does not name it).
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    /// How many members it has, including those beyond the list's cap.
    pub member_count: u32,
    /// The first `min(member_count, MAX_MILESTONE_MEMBERS)` distinct qualified members, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<MilestoneMemberSeen>,
    /// Sources of the project that could not be read, by connection id: a member may
    /// be among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unavailable: Vec<String>,
}

impl MilestoneSeen {
    /// Validate a target reading before using it as readiness evidence.
    pub fn validate(&self) -> Result<(), OrchestrationError> {
        valid_identifier(&self.state)?;
        if let Some(reason) = &self.closed_reason {
            valid_identifier(reason)?;
        }
        if self.members.len() != (self.member_count as usize).min(MAX_MILESTONE_MEMBERS) {
            return Err(OrchestrationError::Invalid(
                "milestone member list does not match the reported count",
            ));
        }
        let mut qualified = BTreeSet::new();
        for member in &self.members {
            valid_identifier(&member.connection_id)?;
            valid_native(&member.native_id)?;
            valid_identifier(&member.status)?;
            if !qualified.insert((&member.connection_id, &member.native_id)) {
                return Err(OrchestrationError::Invalid(
                    "milestone member list contains a duplicate ticket",
                ));
            }
        }
        for source in &self.unavailable {
            valid_identifier(source)?;
        }
        Ok(())
    }

    /// Return the complete list, ordered by exact target, connection and native ID.
    /// A caller still needs to check source availability and the registry rule.
    pub fn qualified_members(&self, target_id: &str) -> Option<Vec<TicketKey>> {
        if self.member_count as usize > MAX_MILESTONE_MEMBERS || self.validate().is_err() {
            return None;
        }
        let mut members: Vec<_> = self
            .members
            .iter()
            .map(|member| {
                (
                    target_id.to_owned(),
                    member.connection_id.clone(),
                    member.native_id.clone(),
                )
            })
            .collect();
        members.sort_unstable();
        Some(members)
    }
}

/// HS2-2CR7H3: the last confirmed read of one milestone and whether it can still be
/// trusted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MilestoneFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<MilestoneSeen>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreachable: Option<RunUnreachable>,
}

/// HS2-2CR7H3: a newer account of one milestone. `Some(None)` records that the target
/// answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MilestoneUpdate {
    pub observed: Option<MilestoneSeen>,
    pub unreachable: Option<Option<RunUnreachable>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MilestoneRecord {
    pub owner_checkout_id: String,
    pub target_id: String,
    pub milestone_id: String,
    pub facts: MilestoneFacts,
}

/// HS2-2CR7H3: one member that keeps a `members_finished` milestone prerequisite from
/// holding, with the ticket code that says why (`prerequisite_not_finished`,
/// `gate_failed`, `not_observed`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MilestoneMemberReason {
    pub connection_id: String,
    pub native_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    pub code: String,
}

/// HS2-2CR7H3: what the inspector words a milestone reason with: "Milestone Toolchain
/// 2.0: 6 of 20 tickets not finished: API-15, WEB-35, DOC-9 and 3 more. Due Fri, Dec 4".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MilestoneDetail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    /// The registry state as last read; absent before any read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    pub member_count: u32,
    /// The members that do not hold, sorted by connection and native id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<MilestoneMemberReason>,
}

impl Prerequisite {
    /// The qualified ticket a `ticket` prerequisite names.
    pub fn ticket_key(&self) -> Option<TicketKey> {
        match self {
            Self::Ticket {
                target_id,
                connection_id,
                native_id,
                ..
            } => Some((target_id.clone(), connection_id.clone(), native_id.clone())),
            Self::Validation { .. } | Self::Milestone { .. } => None,
        }
    }

    /// HS2-2CR7H3: the milestone a `milestone` prerequisite names.
    pub fn milestone_key(&self) -> Option<MilestoneKey> {
        match self {
            Self::Milestone {
                target_id,
                milestone_id,
                ..
            } => Some((target_id.clone(), milestone_id.clone())),
            Self::Ticket { .. } | Self::Validation { .. } => None,
        }
    }

    /// The tickets this prerequisite waits on, which are edges of the plan graph when a
    /// step works them: a `ticket` prerequisite's ticket, and (HS2-2CR7H3) the members
    /// last read of a `members_finished` milestone.
    pub fn waited_tickets(&self, facts: &PlanFacts) -> Vec<TicketKey> {
        match self {
            Self::Ticket { .. } => self.ticket_key().into_iter().collect(),
            Self::Validation { .. } => Vec::new(),
            Self::Milestone {
                target_id,
                milestone_id,
                rule,
                ..
            } => match rule {
                MilestoneRule::Closed => Vec::new(),
                MilestoneRule::MembersFinished => facts
                    .milestones
                    .get(&(target_id.clone(), milestone_id.clone()))
                    .and_then(|known| known.observed.as_ref())
                    .and_then(|seen| seen.qualified_members(target_id))
                    .unwrap_or_default(),
            },
        }
    }
}

/// `(target_id, connection_id, native_id)`: a ticket qualified by its target project.
pub type TicketKey = (String, String, String);

pub fn ticket_key(target: &RunTarget) -> TicketKey {
    (
        target.target_id.clone(),
        target.connection_id.clone(),
        target.native_id.clone(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanStep {
    pub step_id: String,
    pub owner_checkout_id: String,
    /// The orchestration ticket the work is for.
    pub ticket: RunTicket,
    /// The exact target ticket the step works. One step per target ticket.
    pub target: RunTarget,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prerequisites: Vec<Prerequisite>,
    /// HS2-2FG91X: resources the session working this step must hold, sorted. They
    /// are not prerequisites: readiness ignores them and the scheduler waits on them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<ResourceNeed>,
    /// HS2-HCW7MD: the AI tool the planner would prefer for this work, by plugin id.
    /// A preference only: the scheduler tries it first (HS2-TH53NN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// HS2-TH53NN: the model preferred for this work, with `tool` or any tool that
    /// offers it. A preference only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// HS2-ZY4Z4G: what the target's machine must be for this work: OS, architecture,
    /// AI tools, toolchains, memory, GPU. Readiness ignores them; the scheduler places
    /// the work only where they are met.
    #[serde(default, skip_serializing_if = "StepRequirements::is_empty")]
    pub requirements: StepRequirements,
    /// Starts at 1 and grows with every changed definition.
    pub revision: u32,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

/// What a caller supplies to plan a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPlanStep {
    pub ticket: RunTicket,
    pub target: RunTarget,
    pub prerequisites: Vec<Prerequisite>,
    pub resources: Vec<ResourceNeed>,
    /// HS2-HCW7MD: the preferred AI tool, if any.
    pub tool: Option<String>,
    /// HS2-TH53NN: the preferred model, if any.
    pub model: Option<String>,
    /// HS2-ZY4Z4G: what the target's machine must be, normalized.
    pub requirements: StepRequirements,
}

/// A target ticket as of one successful read. Codes and identifiers only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketSeen {
    pub at_ms: u64,
    /// False when the target answered that it has no such ticket.
    pub exists: bool,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// Absent when the read did not say, as with a run's observation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_next: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at_ms: Option<u64>,
    /// HS2-JSF985: whether the ticket carried the speculation opt-out tag. Absent
    /// when the read did not say, which never counts as "not opted out".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opted_out: Option<bool>,
    /// HS2-J89JC7: the ticket's display slug, an identifier for the timeline. Absent
    /// when the read did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// HS2-QY5YRN: what the read said about the ticket's due date, with its project's
    /// time zone. Absent when the read did not say (a run's observation, an older
    /// host); a read of a ticket without a date has one with no date in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<super::TicketDue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_focus_admitted: Option<bool>,
    /// The complete project settings could not be read. Preserve the existing
    /// provisional-policy refusal when that is the step's readiness level.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub work_focus_settings_unavailable: bool,
}

/// The last confirmed state of one target ticket and whether it can still be trusted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<TicketSeen>,
    /// Set while the target could not be confirmed; `observed` is then stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreachable: Option<RunUnreachable>,
}

impl TicketFacts {
    /// Combine two accounts of the same ticket. The newer read wins, and `other` wins
    /// a tie, so a caller passes the live account second. The priority inputs only
    /// the older read may hold are kept. An outage counts only when it began at or
    /// after the newest read, so a late report of an old outage never makes a
    /// fresher read stale.
    pub fn merge(self, other: Self) -> Self {
        let observed = match (self.observed, other.observed) {
            (Some(a), Some(b)) => {
                let (mut newer, older) = if b.at_ms >= a.at_ms { (b, a) } else { (a, b) };
                if newer.exists {
                    newer.priority = newer.priority.or(older.priority);
                    newer.up_next = newer.up_next.or(older.up_next);
                    newer.created_at_ms = newer.created_at_ms.or(older.created_at_ms);
                    newer.opted_out = newer.opted_out.or(older.opted_out);
                    newer.slug = newer.slug.or(older.slug);
                    newer.due = newer.due.or(older.due);
                    if newer.work_focus_admitted.is_none() {
                        newer.work_focus_admitted = older.work_focus_admitted;
                        newer.work_focus_settings_unavailable =
                            older.work_focus_settings_unavailable;
                    }
                }
                Some(newer)
            }
            (a, b) => a.or(b),
        };
        let unreachable = match (self.unreachable, other.unreachable) {
            (Some(a), Some(b)) => Some(if b.since_ms > a.since_ms { b } else { a }),
            (a, b) => a.or(b),
        }
        .filter(|down| {
            observed
                .as_ref()
                .is_none_or(|seen| down.since_ms >= seen.at_ms)
        });
        Self {
            observed,
            unreachable,
        }
    }

    /// The read that can be relied on now, or the code of why none can.
    pub(super) fn fresh(&self) -> Result<&TicketSeen, &'static str> {
        match (&self.unreachable, &self.observed) {
            (Some(_), _) => Err("target_unreachable"),
            (None, None) => Err("not_observed"),
            (None, Some(seen)) => Ok(seen),
        }
    }
}

/// The rolled-up gates a prerequisite is judged by (§26.13). Superseded gates are
/// already left out by the roll-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateFacts {
    pub ci: GateState,
    pub ci_reason: Option<String>,
    pub deployment: Option<GateState>,
    /// HS2-GD3NNK: the review verdict; `None` when no review was requested.
    pub review: Option<GateState>,
    /// The commits the standing CI gates are about.
    pub commits: Vec<String>,
    /// HS2-JSF985: the standing CI gates themselves, oldest link first.
    pub gate_ids: Vec<String>,
}

impl GateFacts {
    /// No gate stands.
    pub fn none() -> Self {
        Self::from(&summarize(Vec::new()))
    }
}

impl From<&GateSummary> for GateFacts {
    fn from(summary: &GateSummary) -> Self {
        Self {
            ci: summary.ci,
            ci_reason: summary.ci_reason.clone(),
            deployment: summary.deployment,
            review: summary.review,
            commits: summary.commits.clone(),
            gate_ids: summary
                .gates
                .iter()
                .filter(|gate| gate.kind == GateKind::Ci)
                .map(|gate| gate.gate_id.clone())
                .collect(),
        }
    }
}

/// Everything evaluation reads. The runtime fills it from this machine's records.
#[derive(Debug, Clone, Default)]
pub struct PlanFacts {
    pub tickets: BTreeMap<TicketKey, TicketFacts>,
    /// Tickets an unfinished run stands on.
    pub active: BTreeSet<TicketKey>,
    /// Canonical target tickets whose current milestone-backed work is still held.
    pub speculation_held: BTreeSet<TicketKey>,
    /// The gates of the latest run on a ticket.
    pub gates: BTreeMap<TicketKey, GateFacts>,
    /// The gates of one commit for a qualified target ticket.
    pub commit_gates: BTreeMap<(TicketKey, String), GateFacts>,
    /// HS2-SHH7WW: which targets are sites of one project. A step and a prerequisite
    /// naming one ticket through two sites of a project name the same ticket.
    pub sites: ProjectSites,
    /// The evidence of a validation step: `(connection_id, native_id, step_id)` of
    /// the orchestration ticket. Absent when the step is not defined.
    pub validations: BTreeMap<(String, String, String), (ValidationState, Option<String>)>,
    /// HS2-2CR7H3: the last read of each milestone a step requires. Its members' own
    /// facts (reads, runs, gates) are in `tickets` and `gates` like any ticket's.
    pub milestones: BTreeMap<MilestoneKey, MilestoneFacts>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessLevel {
    /// Every prerequisite is confirmed: tickets finished, gates green, evidence
    /// passed. The only level work is dispatched on by default.
    Confirmed,
    /// Nothing is against the step, but at least one prerequisite rests on an
    /// integrated commit whose gate is still pending or whose ticket is not yet
    /// confirmed finished. `base_commits` names those commits.
    Provisional,
    /// A prerequisite is confirmed not to hold.
    Blocked,
    /// Nothing is known to be against the step, but something it rests on could not
    /// be confirmed.
    Stale,
    /// The step's prerequisites lead back to itself.
    Cyclic,
    /// An unfinished run already stands on the step's ticket.
    InProgress,
    /// The step's own ticket is confirmed finished.
    Finished,
}

impl ReadinessLevel {
    pub const ALL: [Self; 7] = [
        Self::Confirmed,
        Self::Provisional,
        Self::Blocked,
        Self::Stale,
        Self::Cyclic,
        Self::InProgress,
        Self::Finished,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Provisional => "provisional",
            Self::Blocked => "blocked",
            Self::Stale => "stale",
            Self::Cyclic => "cyclic",
            Self::InProgress => "in_progress",
            Self::Finished => "finished",
        }
    }

    /// Work exists that could be started at some level.
    pub fn is_ready(self) -> bool {
        matches!(self, Self::Confirmed | Self::Provisional)
    }

    /// Why a dispatch is refused at this level; `None` when it is not.
    pub fn refusal(self) -> Option<ReadinessError> {
        match self {
            Self::Confirmed | Self::InProgress | Self::Finished => None,
            Self::Provisional => Some(ReadinessError::Provisional),
            Self::Blocked => Some(ReadinessError::Blocked),
            Self::Stale => Some(ReadinessError::Stale),
            Self::Cyclic => Some(ReadinessError::Cyclic),
        }
    }
}

/// One thing that keeps a step from the confirmed level. A stable code, the
/// prerequisite it is about (absent when it is about the step itself) and, for a
/// provisional prerequisite, the commits it rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadinessReason {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prerequisite: Option<Prerequisite>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
    /// HS2-2CR7H3: for a `milestone` prerequisite, the milestone and its members that do
    /// not hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MilestoneDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepReadiness {
    pub step: PlanStep,
    pub level: ReadinessLevel,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<ReadinessReason>,
    /// The recorded base commits of a provisional step, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_commits: Vec<String>,
    /// Unfinished steps that name this step's ticket as a prerequisite, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unblocks: Vec<String>,
    /// The steps of the cycle a cyclic step is part of, itself included, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cycle: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessError {
    StepNotFound,
    /// A dispatch was refused at this level. A person may override it.
    Blocked,
    Stale,
    Cyclic,
    /// Only prerequisites with a pending gate stand in the way; dispatching on it is
    /// a policy decision this machine does not take yet.
    Provisional,
    /// A person answered no to the override of this exact operation.
    OverrideDenied,
    /// HS2-JSF985: the policies allow provisional work, and the provisional rule
    /// refuses this step. `readiness show` names the reason.
    ProvisionalRefused,
    /// The hosting checkout excluded this ticket from its shared work focus.
    OutsideFocusedMilestones,
    /// HS2-JSF985: the step has no provisional work that could be reopened.
    NotProvisional,
    /// HS2-HCW7MD: Propose Plan found no declared project to plan work in.
    NoTargets,
    /// HS2-HCW7MD: Propose Plan found no open goal ticket to plan.
    NoGoals,
    /// HS2-HCW7MD: the goal ticket named for Propose Plan is not open.
    GoalNotOpen,
    /// HS2-YDY5HJ: the checked-in plan and this change disagree on a step (it changed
    /// since the caller read it, or a machine-local definition differs from the
    /// checked-in one). Refused, never guessed.
    PlanConflict,
    /// HS2-190RDX: no plan update with that id is known here.
    UpdateNotFound,
    /// HS2-190RDX: the plan update is not drafting (applied, failed or cancelled).
    UpdateNotOpen,
    /// HS2-190RDX: the draft and a change made to the live plan meanwhile disagree.
    UpdateConflict,
    /// HS2-190RDX: the merged plan would not be a valid plan.
    UpdateInvalid,
    /// HS2-190RDX: the planner is still at work on another proposal.
    PlannerBusy,
    /// No configured default or backup can start a planner (HS2-DYSNC1).
    PlannerProviderUnavailable,
}

impl ReadinessError {
    pub fn code(self) -> &'static str {
        match self {
            Self::StepNotFound => "readiness_step_not_found",
            Self::Blocked => "readiness_blocked",
            Self::Stale => "readiness_stale",
            Self::Cyclic => "readiness_cyclic",
            Self::Provisional => "readiness_provisional",
            Self::OverrideDenied => "readiness_override_denied",
            Self::ProvisionalRefused => "readiness_provisional_refused",
            Self::OutsideFocusedMilestones => "outside_focused_milestones",
            Self::NotProvisional => "readiness_not_provisional",
            Self::NoTargets => "plan_no_targets",
            Self::NoGoals => "plan_no_goals",
            Self::GoalNotOpen => "plan_goal_not_open",
            Self::PlanConflict => "plan_conflict",
            Self::UpdateNotFound => "plan_update_not_found",
            Self::UpdateNotOpen => "plan_update_not_open",
            Self::UpdateConflict => "plan_update_conflict",
            Self::UpdateInvalid => "plan_update_invalid",
            Self::PlannerBusy => "plan_update_planner_busy",
            Self::PlannerProviderUnavailable => "plan_provider_unavailable",
        }
    }
}

pub(super) enum Verdict {
    Satisfied,
    Provisional(&'static str, Vec<String>),
    Blocked(&'static str),
    Stale(&'static str),
}

fn ticket_verdict(
    key: &TicketKey,
    gates: GateRequirement,
    commit: Option<&String>,
    facts: &PlanFacts,
) -> Verdict {
    if facts.speculation_held.contains(&facts.sites.canonical(key)) {
        return Verdict::Blocked("prerequisite_speculation_held");
    }
    let seen = match facts.tickets.get(key).map(TicketFacts::fresh) {
        None => return Verdict::Stale("not_observed"),
        Some(Err(code)) => return Verdict::Stale(code),
        Some(Ok(seen)) => seen,
    };
    if !seen.exists {
        return Verdict::Blocked("prerequisite_ticket_missing");
    }
    let finished = ticket_finished(&seen.status);
    if gates == GateRequirement::None {
        return if finished {
            Verdict::Satisfied
        } else {
            Verdict::Blocked("prerequisite_not_finished")
        };
    }
    let none = GateFacts::none();
    let gate = match commit {
        Some(commit) => facts.commit_gates.get(&(key.clone(), commit.clone())),
        None => facts.gates.get(key),
    }
    .unwrap_or(&none);
    // The commits a provisional answer rests on. Without one there is no recorded
    // base, so nothing can be built on it.
    let base = || match commit {
        Some(commit) => vec![commit.clone()],
        None => gate.commits.clone(),
    };
    // HS2-GD3NNK: a review still requested, or with changes requested, blocks before
    // anything could be built ahead on the commit.
    if gates == GateRequirement::Review {
        match gate.review {
            Some(GateState::AwaitingApproval) => return Verdict::Blocked("review_pending"),
            Some(GateState::Failed) => return Verdict::Blocked("review_changes_requested"),
            _ => {}
        }
    }
    match gate.ci {
        GateState::Failed => return Verdict::Blocked("gate_failed"),
        GateState::Pending if !base().is_empty() => {
            return Verdict::Provisional("gate_pending", base());
        }
        GateState::Passed => {}
        _ if !finished => return Verdict::Blocked("prerequisite_not_finished"),
        GateState::Unknown if gate.ci_reason.as_deref() == Some("no_gate") => {
            return Verdict::Blocked("gate_not_linked");
        }
        _ => return Verdict::Stale("gate_unknown"),
    }
    if gates == GateRequirement::Deployment {
        match gate.deployment {
            None => return Verdict::Blocked("deployment_not_requested"),
            Some(GateState::Passed) => {}
            Some(GateState::Failed) => return Verdict::Blocked("deployment_failed"),
            Some(GateState::Pending | GateState::AwaitingApproval) => {
                return Verdict::Blocked("deployment_pending");
            }
            Some(GateState::Unknown | GateState::Superseded) => {
                return Verdict::Stale("deployment_unknown");
            }
        }
    }
    if gates == GateRequirement::Review {
        match gate.review {
            None => return Verdict::Blocked("review_not_requested"),
            Some(GateState::Passed) => {}
            Some(GateState::AwaitingApproval) => return Verdict::Blocked("review_pending"),
            Some(GateState::Failed) => return Verdict::Blocked("review_changes_requested"),
            Some(GateState::Pending | GateState::Unknown | GateState::Superseded) => {
                return Verdict::Stale("review_unknown");
            }
        }
    }
    if finished {
        Verdict::Satisfied
    } else if base().is_empty() {
        Verdict::Blocked("prerequisite_not_finished")
    } else {
        // The integrated commit is green; only the ticket's own closure is unconfirmed.
        Verdict::Provisional("prerequisite_not_finished", base())
    }
}

/// HS2-2CR7H3: the ticket codes of a member that mean its gate turned red.
fn red_gate(code: &str) -> bool {
    matches!(
        code,
        "gate_failed" | "deployment_failed" | "review_changes_requested"
    )
}

/// HS2-2CR7H3: a `milestone` prerequisite's verdict and the detail it is worded with.
fn milestone_judgment(
    key: &MilestoneKey,
    rule: MilestoneRule,
    gates: GateRequirement,
    facts: &PlanFacts,
) -> (Verdict, MilestoneDetail) {
    let mut detail = MilestoneDetail {
        title: None,
        due_on: None,
        state: None,
        member_count: 0,
        members: Vec::new(),
    };
    let known = facts.milestones.get(key).cloned().unwrap_or_default();
    let seen = match (&known.unreachable, &known.observed) {
        (Some(_), seen) => {
            if let Some(seen) = seen {
                detail.title.clone_from(&seen.title);
                detail.due_on.clone_from(&seen.due_on);
            }
            return (Verdict::Stale("target_unreachable"), detail);
        }
        (None, None) => return (Verdict::Stale("not_observed"), detail),
        (None, Some(seen)) => seen,
    };
    detail.title.clone_from(&seen.title);
    detail.due_on.clone_from(&seen.due_on);
    detail.state = Some(seen.state.clone());
    detail.member_count = seen.member_count;
    match seen.state.as_str() {
        "conflicted" => return (Verdict::Stale("milestone_registry_conflict"), detail),
        "open" | "closed" => {}
        _ => return (Verdict::Stale("milestone_unavailable"), detail),
    }
    if rule == MilestoneRule::Closed {
        let verdict = match (seen.state.as_str(), seen.closed_reason.as_deref()) {
            ("closed", Some("completed")) => Verdict::Satisfied,
            ("closed", Some("not_planned")) => Verdict::Blocked("milestone_not_planned"),
            ("closed", _) => Verdict::Stale("milestone_unavailable"),
            _ => Verdict::Blocked("milestone_open"),
        };
        return (verdict, detail);
    }
    if seen.validate().is_err() {
        return (Verdict::Stale("not_observed"), detail);
    }
    if seen.member_count as usize > MAX_MILESTONE_MEMBERS {
        return (Verdict::Blocked("milestone_too_large"), detail);
    }
    let (mut blocked, mut red, mut stale) = (false, false, false);
    let mut commits: Vec<String> = Vec::new();
    for member in &seen.members {
        let member_key = (
            key.0.clone(),
            member.connection_id.clone(),
            member.native_id.clone(),
        );
        let code = match ticket_verdict(&member_key, gates, None, facts) {
            Verdict::Satisfied => continue,
            Verdict::Blocked(code) => {
                blocked = true;
                red |= red_gate(code);
                code
            }
            Verdict::Stale(code) => {
                stale = true;
                code
            }
            Verdict::Provisional(code, base) => {
                for commit in base {
                    if !commits.contains(&commit) {
                        commits.push(commit);
                    }
                }
                code
            }
        };
        detail.members.push(MilestoneMemberReason {
            connection_id: member.connection_id.clone(),
            native_id: member.native_id.clone(),
            slug: member.slug.clone(),
            code: code.into(),
        });
    }
    detail
        .members
        .sort_by(|a, b| (&a.connection_id, &a.native_id).cmp(&(&b.connection_id, &b.native_id)));
    commits.sort();
    let verdict = if blocked {
        Verdict::Blocked(if red {
            "milestone_member_red_gate"
        } else {
            "milestone_member_open"
        })
    } else if !seen.unavailable.is_empty() {
        // A member may be in a source that could not be read.
        Verdict::Stale("milestone_source_unavailable")
    } else if stale {
        Verdict::Stale("milestone_member_unverified")
    } else if seen.member_count == 0 {
        Verdict::Blocked("milestone_empty")
    } else if !detail.members.is_empty() {
        Verdict::Provisional("milestone_member_provisional", commits)
    } else {
        Verdict::Satisfied
    };
    (verdict, detail)
}

/// HS2-2CR7H3: the detail a reason about this prerequisite carries, if any.
fn reason_detail(prerequisite: &Prerequisite, facts: &PlanFacts) -> Option<MilestoneDetail> {
    match prerequisite {
        Prerequisite::Milestone { rule, gates, .. } => Some(
            milestone_judgment(
                &prerequisite.milestone_key().unwrap_or_default(),
                *rule,
                gates.unwrap_or_default(),
                facts,
            )
            .1,
        ),
        Prerequisite::Ticket { .. } | Prerequisite::Validation { .. } => None,
    }
}

pub(super) fn verdict(prerequisite: &Prerequisite, facts: &PlanFacts) -> Verdict {
    match prerequisite {
        Prerequisite::Milestone { rule, gates, .. } => {
            milestone_judgment(
                &prerequisite.milestone_key().unwrap_or_default(),
                *rule,
                gates.unwrap_or_default(),
                facts,
            )
            .0
        }
        Prerequisite::Ticket { gates, commit, .. } => ticket_verdict(
            &prerequisite.ticket_key().unwrap_or_default(),
            *gates,
            commit.as_ref(),
            facts,
        ),
        Prerequisite::Validation { ticket, step_id } => match facts.validations.get(&(
            ticket.connection_id.clone(),
            ticket.native_id.clone(),
            step_id.clone(),
        )) {
            None => Verdict::Blocked("validation_step_missing"),
            Some((ValidationState::Passed, _)) => Verdict::Satisfied,
            Some((ValidationState::Failed, _)) => Verdict::Blocked("validation_failed"),
            Some((ValidationState::Running, _)) => Verdict::Blocked("validation_running"),
            Some((ValidationState::Skipped, _)) => Verdict::Blocked("validation_skipped"),
            Some((ValidationState::Unavailable, _)) => Verdict::Blocked("validation_unavailable"),
            Some((ValidationState::Cancelled, _)) => Verdict::Blocked("validation_cancelled"),
            Some((ValidationState::Unverified, reason)) => match reason.as_deref() {
                Some("not_run") => Verdict::Blocked("validation_not_run"),
                // Evidence for an earlier definition proves nothing about this one.
                Some("step_changed") => Verdict::Blocked("validation_step_changed"),
                _ => Verdict::Stale("validation_unverified"),
            },
        },
    }
}

/// For each step, the steps it can reach through prerequisites (itself only when a
/// path leads back).
fn reachable(edges: &[Vec<usize>]) -> Vec<BTreeSet<usize>> {
    (0..edges.len())
        .map(|start| {
            let mut seen = BTreeSet::new();
            let mut stack = edges[start].clone();
            while let Some(next) = stack.pop() {
                if seen.insert(next) {
                    stack.extend(edges[next].iter().copied());
                }
            }
            seen
        })
        .collect()
}

/// The readiness of every step of one plan, ordered by step id. Deterministic: the
/// same steps and facts give the same answer whatever order they arrive in.
pub fn evaluate_plan(steps: &[PlanStep], facts: &PlanFacts) -> Vec<StepReadiness> {
    let mut steps: Vec<&PlanStep> = steps.iter().collect();
    steps.sort_by(|a, b| a.step_id.cmp(&b.step_id));
    // HS2-SHH7WW: edges join tickets by project, whichever site names them.
    let by_ticket: BTreeMap<TicketKey, usize> = steps
        .iter()
        .enumerate()
        .map(|(index, step)| (facts.sites.ticket_key(&step.target), index))
        .collect();
    let edges: Vec<Vec<usize>> = steps
        .iter()
        .map(|step| {
            let mut edges: Vec<usize> = step
                .prerequisites
                .iter()
                .flat_map(|prerequisite| prerequisite.waited_tickets(facts))
                .filter_map(|key| by_ticket.get(&facts.sites.canonical(&key)).copied())
                .collect();
            edges.sort_unstable();
            edges.dedup();
            edges
        })
        .collect();
    let reach = reachable(&edges);
    let mut answers: Vec<StepReadiness> = steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let key = ticket_key(&step.target);
            let mut answer = StepReadiness {
                step: (*step).clone(),
                level: ReadinessLevel::Confirmed,
                reasons: Vec::new(),
                base_commits: Vec::new(),
                unblocks: Vec::new(),
                cycle: Vec::new(),
            };
            let own = |code: &str| ReadinessReason {
                code: code.into(),
                prerequisite: None,
                commits: Vec::new(),
                milestone: None,
            };
            if facts.active.contains(&key) {
                answer.level = ReadinessLevel::InProgress;
                return answer;
            }
            let seen = facts
                .tickets
                .get(&key)
                .map_or(Err("not_observed"), TicketFacts::fresh);
            if seen.is_ok_and(|seen| seen.exists && ticket_finished(&seen.status)) {
                answer.level = ReadinessLevel::Finished;
                return answer;
            }
            if reach[index].contains(&index) {
                answer.level = ReadinessLevel::Cyclic;
                answer.reasons.push(own("plan_cycle"));
                answer.cycle = reach[index]
                    .iter()
                    .filter(|other| reach[**other].contains(&index))
                    .map(|other| steps[*other].step_id.clone())
                    .collect();
                answer.cycle.sort();
                return answer;
            }
            match seen {
                Err(code) => {
                    answer.level = ReadinessLevel::Stale;
                    answer.reasons.push(own(code));
                    return answer;
                }
                Ok(seen) if !seen.exists => {
                    answer.level = ReadinessLevel::Blocked;
                    answer.reasons.push(own("target_ticket_missing"));
                    return answer;
                }
                Ok(seen)
                    if seen.work_focus_admitted == Some(false)
                        && !seen.work_focus_settings_unavailable =>
                {
                    answer.level = ReadinessLevel::Blocked;
                    answer.reasons.push(own("outside_focused_milestones"));
                    return answer;
                }
                Ok(_) => {}
            }
            let (mut blocked, mut stale) = (false, false);
            for prerequisite in &step.prerequisites {
                let (code, commits) = match verdict(prerequisite, facts) {
                    Verdict::Satisfied => continue,
                    Verdict::Provisional(code, commits) => (code, commits),
                    Verdict::Blocked(code) => {
                        blocked = true;
                        // A prerequisite inside a cycle cannot be reached by planned work.
                        let cyclic = prerequisite.waited_tickets(facts).iter().any(|key| {
                            by_ticket
                                .get(&facts.sites.canonical(key))
                                .is_some_and(|other| reach[*other].contains(other))
                        });
                        (
                            if cyclic {
                                "prerequisite_in_cycle"
                            } else {
                                code
                            },
                            Vec::new(),
                        )
                    }
                    Verdict::Stale(code) => {
                        stale = true;
                        (code, Vec::new())
                    }
                };
                for commit in &commits {
                    if !answer.base_commits.contains(commit) {
                        answer.base_commits.push(commit.clone());
                    }
                }
                answer.reasons.push(ReadinessReason {
                    code: code.into(),
                    prerequisite: Some(prerequisite.clone()),
                    commits,
                    milestone: reason_detail(prerequisite, facts),
                });
            }
            answer.level = if blocked {
                ReadinessLevel::Blocked
            } else if stale {
                ReadinessLevel::Stale
            } else if answer.reasons.is_empty() {
                ReadinessLevel::Confirmed
            } else {
                ReadinessLevel::Provisional
            };
            if answer.level != ReadinessLevel::Provisional {
                if seen.is_ok_and(|seen| seen.work_focus_settings_unavailable) {
                    answer.level = ReadinessLevel::Blocked;
                    answer.reasons.push(own("outside_focused_milestones"));
                }
                answer.base_commits.clear();
            }
            answer.base_commits.sort();
            answer
        })
        .collect();
    let finished: Vec<bool> = answers
        .iter()
        .map(|answer| answer.level == ReadinessLevel::Finished)
        .collect();
    for (index, answer) in answers.iter_mut().enumerate() {
        answer.unblocks = edges
            .iter()
            .enumerate()
            .filter(|(other, edges)| !finished[*other] && edges.contains(&index))
            .map(|(other, _)| steps[other].step_id.clone())
            .collect();
    }
    answers
}

/// The level last published for a step, so a change is reported once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishedLevel {
    pub level: ReadinessLevel,
    pub since_ms: u64,
    /// Counts this step's level changes; it identifies the change as an event.
    pub seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRecord {
    pub step: PlanStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<PublishedLevel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketRecord {
    pub owner_checkout_id: String,
    pub target: RunTarget,
    pub facts: TicketFacts,
}

/// A step whose published level changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelChange {
    pub step_id: String,
    pub from: Option<ReadinessLevel>,
    pub to: ReadinessLevel,
    pub seq: u64,
}

/// A newer account of one ticket. `Some(None)` records that the target answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketUpdate {
    pub observed: Option<TicketSeen>,
    pub unreachable: Option<Option<RunUnreachable>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    schema_version: u32,
    /// HS2-YDY5HJ: step definitions of a plan kept before it was checked in, read
    /// together with the checked-in steps until the next write moves them there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    steps: Vec<PlanRecord>,
    /// HS2-YDY5HJ: the level this machine last published per step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    levels: Vec<LevelRecord>,
    #[serde(default)]
    tickets: Vec<TicketRecord>,
    /// HS2-2CR7H3: the last read of each milestone a step requires. Written only while
    /// one is required, so a plan without milestones keeps its earlier shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    milestones: Vec<MilestoneRecord>,
}

/// The level this machine last published for one step of one owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelRecord {
    owner_checkout_id: String,
    step_id: String,
    published: PublishedLevel,
}

/// What moving a machine-local plan into the checked-in one did (HS2-YDY5HJ).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanMigration {
    /// Steps written to the checked-in plan.
    pub migrated: Vec<String>,
    /// Steps the checked-in plan already held unchanged.
    pub already_shared: Vec<String>,
    /// Local definitions a person chose to drop for the checked-in ones.
    pub discarded: Vec<String>,
    /// The checked-in plan's revision afterwards, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

/// HS2-F1BKQ0: whether the owner's plan can be read, and if not why, without failing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanHealth {
    /// `ok`, `conflict` or `damaged`.
    pub state: String,
    /// For `damaged`: which file, `checked_in` or `local`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// For `damaged`: `corrupt` or `unsupported_version`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// For `conflict`: every step id involved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    /// Of those, the ones this machine kept before the plan was checked in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local: Vec<String>,
    /// A person's `readiness migrate` with `discard_local` would resolve it.
    #[serde(default)]
    pub discard_resolves: bool,
}

impl PlanHealth {
    fn damaged(file: &str, error: &OrchestrationError) -> Option<Self> {
        let reason = match error {
            OrchestrationError::Corrupt => "corrupt",
            OrchestrationError::UnsupportedVersion { .. } => "unsupported_version",
            _ => return None,
        };
        Some(Self {
            state: "damaged".into(),
            file: Some(file.into()),
            reason: Some(reason.into()),
            ..Self::default()
        })
    }
}

/// Where an owner's checkout is on this machine.
type RootOf =
    std::sync::Arc<dyn Fn(&str) -> Result<std::path::PathBuf, OrchestrationError> + Send + Sync>;

/// HS2-EPRWB6: the grouping of an owner's manifest with each site's sources joined to
/// its home's by this machine's bindings.
type BindSites = std::sync::Arc<dyn Fn(&str, ProjectSites) -> ProjectSites + Send + Sync>;

/// The plan: step definitions checked in beside the manifest (HS2-YDY5HJ), and the
/// tickets this machine read for them and the levels it published, machine-local.
///
/// HS2-EPRWB6: a checked-in step names each ticket by the home site's connection id
/// ([`ProjectSites::shared_connection`]), which every machine binding the home shares,
/// and is read back with this machine's own id for the site it names
/// ([`ProjectSites::local_connection`]).
#[derive(Clone)]
pub struct PlanRegistry {
    storage: Storage,
    root_of: RootOf,
    bind_sites: Option<BindSites>,
    /// HS2-190RDX: the home whose plan-update draft this registry reads and writes in
    /// place of the checked-in plan. `None` for the live plan.
    draft_home: Option<std::path::PathBuf>,
}

impl PlanRegistry {
    /// `root_of` names the checkout directory of an owner checkout id on this machine.
    pub fn new(
        home: &Path,
        root_of: impl Fn(&str) -> Result<std::path::PathBuf, OrchestrationError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            storage: Storage::machine_named(home, "orchestration-plan.json"),
            root_of: std::sync::Arc::new(root_of),
            bind_sites: None,
            draft_home: None,
        }
    }

    /// HS2-190RDX: the same plan as seen by an open plan update of `owner_checkout_id`:
    /// its definitions are the update's machine-local draft, and its ticket reads are
    /// the draft's own, so nothing it writes touches the live plan, its reads or levels.
    pub fn for_update(
        &self,
        home: &Path,
        owner_checkout_id: &str,
    ) -> Result<Self, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        Ok(Self {
            storage: super::plan_update::PlanUpdateStore::observed_storage(home, owner_checkout_id),
            root_of: self.root_of.clone(),
            bind_sites: self.bind_sites.clone(),
            draft_home: Some(home.into()),
        })
    }

    /// HS2-190RDX: the owner's live definitions as checked in (shared connection ids),
    /// the ones this machine kept before the plan was checked in included, with the
    /// checked-in revision. The base an update starts from.
    pub fn checked_in_steps(
        &self,
        owner_checkout_id: &str,
    ) -> Result<(Vec<SharedStep>, Option<String>), OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let shared = self.shared(owner_checkout_id)?.read()?;
        let file = self.read_file()?;
        let checked_in: &[SharedStep] = shared.as_ref().map_or(&[], |document| &document.steps);
        let steps = merge_steps(checked_in, &legacy(&file, owner_checkout_id))
            .map_err(|_| OrchestrationError::Readiness(ReadinessError::PlanConflict))?;
        Ok((steps, shared.map(|document| document.revision)))
    }

    /// HS2-38MFXT: the template holds checked in with the owner's plan, ordered by
    /// operation id. Reads only.
    pub fn holds(&self, owner_checkout_id: &str) -> Result<Vec<PlanHold>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        Ok(self
            .shared(owner_checkout_id)?
            .read()?
            .map(|document| document.holds)
            .unwrap_or_default())
    }

    /// HS2-38MFXT: the owner's live steps a checked-in hold keeps for a person's accept,
    /// by step id, with the hold of each. Reads only.
    pub fn held_steps(
        &self,
        owner_checkout_id: &str,
    ) -> Result<BTreeMap<String, PlanHold>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let Some(document) = self
            .shared(owner_checkout_id)?
            .read()?
            .filter(|document| !document.holds.is_empty())
        else {
            return Ok(BTreeMap::new());
        };
        let file = self.read_file()?;
        let steps = merge_steps(&document.steps, &legacy(&file, owner_checkout_id))
            .map_err(|_| OrchestrationError::Readiness(ReadinessError::PlanConflict))?;
        Ok(held_plan_steps(&document.holds, &steps)
            .into_iter()
            .map(|(step_id, hold)| (step_id, hold.clone()))
            .collect())
    }

    /// HS2-38MFXT: change the owner's checked-in holds under the plan's lock. `change`
    /// gets the holds and the live steps; nothing is written when it leaves the holds
    /// as they were, and nothing at all when it fails.
    pub fn update_holds<R>(
        &self,
        owner_checkout_id: &str,
        tx: &mut Transaction<'_>,
        change: impl FnOnce(&mut Vec<PlanHold>, &[SharedStep]) -> Result<R, OrchestrationError>,
    ) -> Result<R, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let shared = self.shared(owner_checkout_id)?;
        let _shared_lock = shared.lock()?;
        let current = shared.read()?;
        let file = self.read_file()?;
        let checked_in: &[SharedStep] = current.as_ref().map_or(&[], |document| &document.steps);
        let steps = merge_steps(checked_in, &legacy(&file, owner_checkout_id))
            .map_err(|_| OrchestrationError::Readiness(ReadinessError::PlanConflict))?;
        let mut holds = current
            .as_ref()
            .map(|document| document.holds.clone())
            .unwrap_or_default();
        let answer = change(&mut holds, &steps)?;
        shared.write_holds_locked(current.as_ref(), holds, tx)?;
        Ok(answer)
    }

    /// HS2-MGG1GM: retire the owner's checked-in holds of `closed_operations` (their
    /// goal is closed or gone) that hold no live step, under the plan's lock, so two
    /// machines retiring at once both end with the same plan. Answers the operation ids
    /// retired by this call; a hold already retired (by another machine) writes nothing.
    pub fn retire_holds(
        &self,
        owner_checkout_id: &str,
        closed_operations: &BTreeSet<String>,
        tx: &mut Transaction<'_>,
    ) -> Result<Vec<String>, OrchestrationError> {
        if closed_operations.is_empty() {
            return Ok(Vec::new());
        }
        self.update_holds(owner_checkout_id, tx, |holds, steps| {
            Ok(retire_plan_holds(holds, steps, |hold| {
                closed_operations.contains(&hold.operation_id)
            }))
        })
    }

    /// HS2-190RDX: swap the live plan to an update's draft in one write of the
    /// checked-in plan, under its lock: the three-way merge of `base` (the live steps
    /// when the update opened), the live steps now and `draft` ([`merge_update`]). A
    /// refused merge writes nothing. `observed` are the draft's ticket reads; those the
    /// new plan names are kept here, so new steps start from what the planner read.
    pub fn apply_update(
        &self,
        owner_checkout_id: &str,
        base: &[SharedStep],
        draft: &[SharedStep],
        observed: Vec<TicketRecord>,
        milestones: Vec<MilestoneRecord>,
        tx: &mut Transaction<'_>,
    ) -> Result<Result<(PlanSwap, Option<String>), MergeRefusal>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let sites = self.sites(owner_checkout_id)?;
        let shared = self.shared(owner_checkout_id)?;
        let _shared_lock = shared.lock()?;
        let _lock = self.storage.lock()?;
        let mut file = self.read_file()?;
        let (_, current) = self.migrate_locked(owner_checkout_id, &shared, &mut file, false, tx)?;
        let live: &[SharedStep] = current.as_ref().map_or(&[], |document| &document.steps);
        let (steps, swap) = match merge_update(base, live, draft) {
            Ok(merged) => merged,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let definitions: Vec<PlanStep> = steps
            .iter()
            .map(|step| localized(step.step(owner_checkout_id), &sites))
            .collect();
        for step in &definitions {
            if validate_step(step).is_err() {
                return Ok(Err(MergeRefusal {
                    reason: super::plan_update::plan_update_reason::INVALID,
                    conflicts: vec![step.step_id.clone()],
                }));
            }
        }
        // As in a definition (HS2-G052RV): the reads first, then the steps.
        let mut seen = false;
        for record in observed {
            if record.owner_checkout_id != owner_checkout_id {
                continue;
            }
            let update = TicketUpdate {
                observed: record.facts.observed,
                unreachable: Some(record.facts.unreachable),
            };
            seen |= apply_observation(
                &mut file,
                owner_checkout_id,
                &definitions,
                &record.target,
                update,
            );
        }
        // HS2-2CR7H3: and the milestones the planner read.
        for record in milestones {
            if record.owner_checkout_id != owner_checkout_id {
                continue;
            }
            let update = MilestoneUpdate {
                observed: record.facts.observed,
                unreachable: Some(record.facts.unreachable),
            };
            seen |= apply_milestone_observation(
                &mut file,
                owner_checkout_id,
                &definitions,
                &(record.target_id, record.milestone_id),
                update,
            );
        }
        if seen {
            self.write_file(&file)?;
        }
        let document = shared.write_locked(current.as_ref(), steps, tx)?;
        if prune(&mut file, owner_checkout_id, &definitions) {
            self.write_file(&file)?;
        }
        Ok(Ok((swap, document.map(|document| document.revision))))
    }

    /// HS2-EPRWB6: join each site's sources to its home's with `bind`, which receives
    /// the owner checkout id and the manifest's grouping (for example from this
    /// machine's bindings). Without it, connection ids are compared as they are.
    #[must_use]
    pub fn with_sites(
        mut self,
        bind: impl Fn(&str, ProjectSites) -> ProjectSites + Send + Sync + 'static,
    ) -> Self {
        self.bind_sites = Some(std::sync::Arc::new(bind));
        self
    }

    fn shared(&self, owner_checkout_id: &str) -> Result<SharedPlanStore, OrchestrationError> {
        if let Some(home) = &self.draft_home {
            return Ok(SharedPlanStore::draft(home, owner_checkout_id));
        }
        Ok(SharedPlanStore::new(&(self.root_of)(owner_checkout_id)?)
            .noting(self.storage.anchor(), owner_checkout_id))
    }

    fn read_file(&self) -> Result<PlanFile, OrchestrationError> {
        let Some(bytes) = self.storage.read(MAX_PLAN_BYTES)? else {
            return Ok(PlanFile {
                schema_version: ORCHESTRATION_VERSION,
                steps: Vec::new(),
                levels: Vec::new(),
                tickets: Vec::new(),
                milestones: Vec::new(),
            });
        };
        let mut file: PlanFile = decode(&bytes)?;
        for record in &file.steps {
            validate_step(&record.step).map_err(|_| OrchestrationError::Corrupt)?;
        }
        for record in &file.tickets {
            valid_identifier(&record.owner_checkout_id)
                .and_then(|()| validate_target(&record.target))
                .map_err(|_| OrchestrationError::Corrupt)?;
        }
        for record in &file.levels {
            valid_identifier(&record.owner_checkout_id)
                .and_then(|()| valid_token(&record.step_id))
                .map_err(|_| OrchestrationError::Corrupt)?;
        }
        for record in &file.milestones {
            valid_identifier(&record.owner_checkout_id)
                .and_then(|()| validate_milestone_key(&record.target_id, &record.milestone_id))
                .and_then(|()| match &record.facts.observed {
                    Some(seen) => seen.validate(),
                    None => Ok(()),
                })
                .map_err(|_| OrchestrationError::Corrupt)?;
        }
        // A level kept on a step record before HS2-YDY5HJ is this machine's level.
        for record in &mut file.steps {
            if let Some(published) = record.published.take()
                && !file.levels.iter().any(|level| {
                    level.owner_checkout_id == record.step.owner_checkout_id
                        && level.step_id == record.step.step_id
                })
            {
                file.levels.push(LevelRecord {
                    owner_checkout_id: record.step.owner_checkout_id.clone(),
                    step_id: record.step.step_id.clone(),
                    published,
                });
            }
        }
        Ok(file)
    }

    fn write_file(&self, file: &PlanFile) -> Result<(), OrchestrationError> {
        let bytes = serde_json::to_vec(file).map_err(|_| OrchestrationError::Corrupt)?;
        self.storage.write(&bytes, MAX_PLAN_BYTES)
    }

    /// The owner's step definitions: the checked-in ones merged by step id with any
    /// this machine kept before they were checked in. A conflict is refused.
    ///
    /// HS2-EPRWB6: each ticket is named with this machine's id for its site.
    fn steps_of(
        &self,
        owner_checkout_id: &str,
        shared: Option<&SharedPlan>,
        file: &PlanFile,
        sites: &ProjectSites,
    ) -> Result<Vec<PlanStep>, OrchestrationError> {
        let checked_in: &[SharedStep] = shared.map_or(&[], |document| &document.steps);
        let local: Vec<SharedStep> = legacy(file, owner_checkout_id);
        let merged = merge_steps(checked_in, &local)
            .map_err(|_| OrchestrationError::Readiness(ReadinessError::PlanConflict))?;
        let steps: Vec<PlanStep> = merged
            .iter()
            .map(|step| localized(step.step(owner_checkout_id), sites))
            .collect();
        for step in &steps {
            validate_step(step).map_err(|_| OrchestrationError::Corrupt)?;
        }
        Ok(steps)
    }

    /// The owner's step definitions now, ordered by step id.
    fn definitions(&self, owner_checkout_id: &str) -> Result<Vec<PlanStep>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let sites = self.sites(owner_checkout_id)?;
        let shared = self.shared(owner_checkout_id)?.read()?;
        let file = self.read_file()?;
        self.steps_of(owner_checkout_id, shared.as_ref(), &file, &sites)
    }

    /// True when the owner plans nothing. Cheap enough to ask on every event.
    pub fn is_empty(&self, owner_checkout_id: &str) -> Result<bool, OrchestrationError> {
        Ok(self.definitions(owner_checkout_id)?.is_empty())
    }

    /// The checked-in plan's revision, when one is checked in.
    pub fn revision(&self, owner_checkout_id: &str) -> Result<Option<String>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        Ok(self
            .shared(owner_checkout_id)?
            .read()?
            .map(|document| document.revision))
    }

    /// The owner's steps with the levels this machine published, ordered by step id.
    pub fn records(&self, owner_checkout_id: &str) -> Result<Vec<PlanRecord>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let sites = self.sites(owner_checkout_id)?;
        let shared = self.shared(owner_checkout_id)?.read()?;
        let file = self.read_file()?;
        let steps = self.steps_of(owner_checkout_id, shared.as_ref(), &file, &sites)?;
        Ok(steps
            .into_iter()
            .map(|step| {
                let published = file
                    .levels
                    .iter()
                    .find(|level| {
                        level.owner_checkout_id == owner_checkout_id
                            && level.step_id == step.step_id
                    })
                    .map(|level| level.published.clone());
                PlanRecord { step, published }
            })
            .collect())
    }

    pub fn get(
        &self,
        owner_checkout_id: &str,
        step_id: &str,
    ) -> Result<PlanStep, OrchestrationError> {
        valid_token(step_id)?;
        self.definitions(owner_checkout_id)?
            .into_iter()
            .find(|step| step.step_id == step_id)
            .ok_or(OrchestrationError::Readiness(ReadinessError::StepNotFound))
    }

    /// The step that works this exact target ticket, when one is planned. HS2-SHH7WW:
    /// a step planned through another site of the ticket's project is that step.
    pub fn find_target(
        &self,
        owner_checkout_id: &str,
        target: &RunTarget,
    ) -> Result<Option<PlanStep>, OrchestrationError> {
        let sites = self.sites(owner_checkout_id)?;
        let steps = self.definitions(owner_checkout_id)?;
        Ok(steps
            .iter()
            .find(|step| step.target == *target)
            .or_else(|| {
                steps
                    .iter()
                    .find(|step| sites.same_ticket(&step.target, target))
            })
            .cloned())
    }

    /// HS2-SHH7WW: which targets of the owner's manifest are sites of one project.
    /// HS2-EPRWB6: with the sources joined when the registry was given a binding.
    pub fn sites(&self, owner_checkout_id: &str) -> Result<ProjectSites, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        // HS2-190RDX: the manifest is the checkout's, also for an update's draft.
        let sites = ManifestStore::new(&(self.root_of)(owner_checkout_id)?).sites()?;
        Ok(match &self.bind_sites {
            Some(bind) if !sites.is_empty() => bind(owner_checkout_id, sites),
            _ => sites,
        })
    }

    /// HS2-F1BKQ0: the plan's state as a value, where every plan read would fail with
    /// `plan_conflict` or a damaged-data error. Reads only; identifiers only.
    pub fn health(&self, owner_checkout_id: &str) -> Result<PlanHealth, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let checked_in = match self.shared(owner_checkout_id)?.read() {
            Ok(document) => document.map(|document| document.steps).unwrap_or_default(),
            Err(error) => return PlanHealth::damaged("checked_in", &error).ok_or(error),
        };
        let file = match self.read_file() {
            Ok(file) => file,
            Err(error) => return PlanHealth::damaged("local", &error).ok_or(error),
        };
        let local = legacy(&file, owner_checkout_id);
        let Err(conflicts) = merge_steps(&checked_in, &local) else {
            return Ok(PlanHealth {
                state: "ok".into(),
                ..PlanHealth::default()
            });
        };
        let kept: Vec<SharedStep> = local
            .iter()
            .filter(|step| !conflicts.contains(&step.step_id))
            .cloned()
            .collect();
        let mine: Vec<String> = conflicts
            .iter()
            .filter(|id| local.iter().any(|step| step.step_id == **id))
            .cloned()
            .collect();
        Ok(PlanHealth {
            state: "conflict".into(),
            discard_resolves: !mine.is_empty() && merge_steps(&checked_in, &kept).is_ok(),
            conflicts,
            local: mine,
            ..PlanHealth::default()
        })
    }

    /// HS2-YDY5HJ: move the definitions this machine kept before the plan was checked
    /// in into the checked-in plan, merged by step id. Repeating it changes nothing. A
    /// conflict is refused with `plan_conflict` and nothing is written, unless a
    /// person asked to `discard_local`: then the conflicting local definitions are
    /// dropped for the checked-in ones. Levels and ticket reads stay on this machine.
    pub fn migrate(
        &self,
        owner_checkout_id: &str,
        discard_local: bool,
        tx: &mut Transaction<'_>,
    ) -> Result<PlanMigration, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let shared = self.shared(owner_checkout_id)?;
        let _shared_lock = shared.lock()?;
        let _lock = self.storage.lock()?;
        let mut file = self.read_file()?;
        let (migration, _) =
            self.migrate_locked(owner_checkout_id, &shared, &mut file, discard_local, tx)?;
        Ok(migration)
    }

    /// Under both locks: merge this owner's local definitions into the checked-in
    /// plan, drop them from `file`, and write both when anything moved.
    fn migrate_locked(
        &self,
        owner_checkout_id: &str,
        shared: &SharedPlanStore,
        file: &mut PlanFile,
        discard_local: bool,
        tx: &mut Transaction<'_>,
    ) -> Result<(PlanMigration, Option<SharedPlan>), OrchestrationError> {
        let current = shared.read()?;
        let local = legacy(file, owner_checkout_id);
        let checked_in: Vec<SharedStep> = current
            .as_ref()
            .map(|document| document.steps.clone())
            .unwrap_or_default();
        let mut migration = PlanMigration::default();
        let mut kept = local.clone();
        if let Err(conflicts) = merge_steps(&checked_in, &kept) {
            if !discard_local {
                return Err(OrchestrationError::Readiness(ReadinessError::PlanConflict));
            }
            kept.retain(|step| !conflicts.contains(&step.step_id));
            migration.discarded = conflicts
                .into_iter()
                .filter(|id| local.iter().any(|step| step.step_id == *id))
                .collect();
            // A local step whose target a checked-in step already works conflicts too.
            if merge_steps(&checked_in, &kept).is_err() {
                return Err(OrchestrationError::Readiness(ReadinessError::PlanConflict));
            }
        }
        for step in &kept {
            if checked_in.iter().any(|shared| shared == step) {
                migration.already_shared.push(step.step_id.clone());
            } else {
                migration.migrated.push(step.step_id.clone());
            }
        }
        let merged = merge_steps(&checked_in, &kept)
            .map_err(|_| OrchestrationError::Readiness(ReadinessError::PlanConflict))?;
        let document = if migration.migrated.is_empty() {
            current
        } else {
            shared.write_locked(current.as_ref(), merged, tx)?
        };
        if !local.is_empty() {
            file.steps
                .retain(|record| record.step.owner_checkout_id != owner_checkout_id);
            self.write_file(file)?;
        }
        migration.revision = document.as_ref().map(|document| document.revision.clone());
        Ok((migration, document))
    }

    /// Plan a step, or change the one that already works the same target ticket. The
    /// same definition again changes nothing; a changed one gets the next revision.
    /// The same target ticket for another orchestration ticket conflicts.
    pub fn define(
        &self,
        owner_checkout_id: &str,
        new: NewPlanStep,
        actor_id: Option<String>,
        tx: &mut Transaction<'_>,
    ) -> Result<(PlanStep, bool), OrchestrationError> {
        self.define_observed(owner_checkout_id, new, None, Vec::new(), actor_id, tx)
    }

    /// HS2-E7HR4R: [`Self::define`] together with the reads of the tickets the step
    /// names, in one write of each file. A step written without them, and observed a
    /// moment later, could be evaluated in between with a prerequisite not yet
    /// observed and published as `stale`. Returns whether the step itself changed.
    ///
    /// HS2-YDY5HJ: the definition is written to the checked-in plan, merged by step
    /// id under its lock; the reads stay on this machine. With `expected_revision`
    /// (0 when no step works the ticket yet) a step that changed since the caller
    /// read it is refused with `plan_conflict`.
    pub fn define_observed(
        &self,
        owner_checkout_id: &str,
        new: NewPlanStep,
        expected_revision: Option<u32>,
        observed: Vec<(RunTarget, TicketUpdate)>,
        actor_id: Option<String>,
        tx: &mut Transaction<'_>,
    ) -> Result<(PlanStep, bool), OrchestrationError> {
        self.define_observed_with(
            owner_checkout_id,
            new,
            expected_revision,
            (observed, Vec::new()),
            actor_id,
            tx,
        )
    }

    /// HS2-2CR7H3: [`Self::define_observed`] with the reads of the milestones the step
    /// requires as well, written before the step as its ticket reads are.
    #[allow(clippy::type_complexity)] // HS2-2CR7H3: the two kinds of read a definition stores together
    pub fn define_observed_with(
        &self,
        owner_checkout_id: &str,
        mut new: NewPlanStep,
        expected_revision: Option<u32>,
        (observed, milestones): (
            Vec<(RunTarget, TicketUpdate)>,
            Vec<(MilestoneKey, MilestoneUpdate)>,
        ),
        actor_id: Option<String>,
        tx: &mut Transaction<'_>,
    ) -> Result<(PlanStep, bool), OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        for (target, update) in &observed {
            validate_update(target, update)?;
        }
        for (key, update) in &milestones {
            validate_milestone_update(key, update)?;
        }
        new.resources.sort();
        // HS2-EPRWB6: the step is checked in with the home's connection ids, so the
        // same ticket defined through any site, on any machine, is written alike.
        let sites = self.sites(owner_checkout_id)?;
        shared_ids(&mut new.target, &mut new.prerequisites, &sites);
        let now_ms = tx.clock.now_ms();
        let shared = self.shared(owner_checkout_id)?;
        let _shared_lock = shared.lock()?;
        let _lock = self.storage.lock()?;
        let mut file = self.read_file()?;
        let (_, current) = self.migrate_locked(owner_checkout_id, &shared, &mut file, false, tx)?;
        let mut steps: Vec<SharedStep> = current
            .as_ref()
            .map(|document| document.steps.clone())
            .unwrap_or_default();
        // HS2-SHH7WW: one step per ticket of a project, whichever site names it.
        let existing = steps
            .iter()
            .position(|step| sites.same_ticket(&step.target, &new.target));
        let found = existing.map_or(0, |index| steps[index].revision);
        if expected_revision.is_some_and(|expected| expected != found) {
            return Err(OrchestrationError::Readiness(ReadinessError::PlanConflict));
        }
        let (step, changed) = match existing {
            Some(index) => {
                let step = &mut steps[index];
                if step.ticket != new.ticket {
                    return Err(OrchestrationError::Conflict);
                }
                // HS2-EPRWB6: a step checked in before the ids were shared is the same
                // definition when it names the same tickets; it is not rewritten.
                let (mut target, mut prerequisites) =
                    (step.target.clone(), step.prerequisites.clone());
                shared_ids(&mut target, &mut prerequisites, &sites);
                if target == new.target
                    && prerequisites == new.prerequisites
                    && step.resources == new.resources
                    && step.tool == new.tool
                    && step.model == new.model
                    && step.requirements == new.requirements
                {
                    (localized(step.step(owner_checkout_id), &sites), false)
                } else {
                    // HS2-SHH7WW: planning the ticket through another site of its
                    // project moves the step to that site.
                    step.target = new.target;
                    step.prerequisites = new.prerequisites;
                    step.resources = new.resources;
                    step.tool = new.tool;
                    step.model = new.model;
                    step.requirements = new.requirements;
                    step.revision = step.revision.saturating_add(1);
                    step.updated_at_ms = now_ms;
                    step.updated_by = actor_id;
                    let step = step.step(owner_checkout_id);
                    validate_step(&step)?;
                    (localized(step, &sites), true)
                }
            }
            None => {
                if steps.len() >= MAX_PLAN_STEPS {
                    return Err(OrchestrationError::Capacity);
                }
                let step = PlanStep {
                    step_id: tx.token(),
                    owner_checkout_id: owner_checkout_id.into(),
                    ticket: new.ticket,
                    target: new.target,
                    prerequisites: new.prerequisites,
                    resources: new.resources,
                    tool: new.tool,
                    model: new.model,
                    requirements: new.requirements,
                    revision: 1,
                    created_at_ms: now_ms,
                    updated_at_ms: now_ms,
                    updated_by: actor_id,
                };
                validate_step(&step)?;
                steps.push(SharedStep::of(&step));
                (localized(step, &sites), true)
            }
        };
        let definitions: Vec<PlanStep> = steps
            .iter()
            .map(|step| localized(step.step(owner_checkout_id), &sites))
            .collect();
        // HS2-G052RV: an evaluation reads the checked-in plan and then this machine's
        // file, without the locks. The reads are therefore written first, so whoever sees
        // the new step also finds its tickets observed. Readings the new definition no
        // longer needs are pruned only once the definition is checked in.
        let mut seen = false;
        for (target, update) in observed {
            seen |= apply_observation(&mut file, owner_checkout_id, &definitions, &target, update);
        }
        for (key, update) in milestones {
            seen |= apply_milestone_observation(
                &mut file,
                owner_checkout_id,
                &definitions,
                &key,
                update,
            );
        }
        if seen {
            self.write_file(&file)?;
        }
        if changed {
            shared.write_locked(current.as_ref(), steps, tx)?;
            if prune(&mut file, owner_checkout_id, &definitions) {
                self.write_file(&file)?;
            }
        }
        Ok((step, changed))
    }

    /// Withdraw a step. Readings kept only for it, and its level, are forgotten here.
    pub fn remove(
        &self,
        owner_checkout_id: &str,
        step_id: &str,
        tx: &mut Transaction<'_>,
    ) -> Result<PlanStep, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        valid_token(step_id)?;
        let sites = self.sites(owner_checkout_id)?;
        let shared = self.shared(owner_checkout_id)?;
        let _shared_lock = shared.lock()?;
        let _lock = self.storage.lock()?;
        let mut file = self.read_file()?;
        let (_, current) = self.migrate_locked(owner_checkout_id, &shared, &mut file, false, tx)?;
        let mut steps: Vec<SharedStep> = current
            .as_ref()
            .map(|document| document.steps.clone())
            .unwrap_or_default();
        let index = steps
            .iter()
            .position(|step| step.step_id == step_id)
            .ok_or(OrchestrationError::Readiness(ReadinessError::StepNotFound))?;
        let removed = localized(steps.remove(index).step(owner_checkout_id), &sites);
        shared.write_locked(current.as_ref(), steps.clone(), tx)?;
        let definitions: Vec<PlanStep> = steps
            .iter()
            .map(|step| localized(step.step(owner_checkout_id), &sites))
            .collect();
        if prune(&mut file, owner_checkout_id, &definitions) {
            self.write_file(&file)?;
        }
        Ok(removed)
    }

    /// The tickets this machine read for the owner's plan.
    pub fn tickets(
        &self,
        owner_checkout_id: &str,
    ) -> Result<Vec<TicketRecord>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        Ok(self
            .read_file()?
            .tickets
            .into_iter()
            .filter(|record| record.owner_checkout_id == owner_checkout_id)
            .collect())
    }

    /// HS2-2CR7H3: the milestones this machine read for the owner's plan.
    pub fn milestones(
        &self,
        owner_checkout_id: &str,
    ) -> Result<Vec<MilestoneRecord>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        Ok(self
            .read_file()?
            .milestones
            .into_iter()
            .filter(|record| record.owner_checkout_id == owner_checkout_id)
            .collect())
    }

    /// HS2-2CR7H3: record a read of one milestone the plan requires, or that it could
    /// not be read, as [`Self::observe`] does for a ticket. Returns whether anything
    /// changed.
    pub fn observe_milestone(
        &self,
        owner_checkout_id: &str,
        key: &MilestoneKey,
        update: MilestoneUpdate,
    ) -> Result<bool, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        validate_milestone_update(key, &update)?;
        let sites = self.sites(owner_checkout_id)?;
        let store = self.shared(owner_checkout_id)?;
        let _lock = self.storage.lock()?;
        let shared = store.read()?;
        let mut file = self.read_file()?;
        let definitions = self.steps_of(owner_checkout_id, shared.as_ref(), &file, &sites)?;
        let pruned = prune(&mut file, owner_checkout_id, &definitions);
        if !apply_milestone_observation(&mut file, owner_checkout_id, &definitions, key, update)
            && !pruned
        {
            return Ok(false);
        }
        self.write_file(&file)?;
        Ok(true)
    }

    /// Record a read of one ticket the plan names, or that it could not be read. A
    /// read older than the stored one is ignored, and a ticket no step names is not
    /// kept. Returns whether anything changed.
    pub fn observe(
        &self,
        owner_checkout_id: &str,
        target: &RunTarget,
        update: TicketUpdate,
    ) -> Result<bool, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        validate_update(target, &update)?;
        let sites = self.sites(owner_checkout_id)?;
        let store = self.shared(owner_checkout_id)?;
        // Read the checked-in steps only under this machine's lock: a definition
        // written meanwhile has its reads stored before this lock is free, so they are
        // never pruned against an older list of steps.
        let _lock = self.storage.lock()?;
        let shared = store.read()?;
        let mut file = self.read_file()?;
        let definitions = self.steps_of(owner_checkout_id, shared.as_ref(), &file, &sites)?;
        let pruned = prune(&mut file, owner_checkout_id, &definitions);
        if !apply_observation(&mut file, owner_checkout_id, &definitions, target, update) && !pruned
        {
            return Ok(false);
        }
        self.write_file(&file)?;
        Ok(true)
    }

    /// Store the levels just computed and return the steps whose level differs from
    /// the one last published. Concurrent callers report each change once.
    pub fn publish(
        &self,
        owner_checkout_id: &str,
        levels: &[(String, ReadinessLevel)],
        now_ms: u64,
    ) -> Result<Vec<LevelChange>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let sites = self.sites(owner_checkout_id)?;
        let store = self.shared(owner_checkout_id)?;
        // As in `observe`: the steps are read under this machine's lock.
        let _lock = self.storage.lock()?;
        let shared = store.read()?;
        let mut file = self.read_file()?;
        let definitions = self.steps_of(owner_checkout_id, shared.as_ref(), &file, &sites)?;
        let pruned = prune(&mut file, owner_checkout_id, &definitions);
        let mut changes = Vec::new();
        for step in &definitions {
            let Some((_, level)) = levels.iter().find(|(id, _)| *id == step.step_id) else {
                continue;
            };
            let at = file.levels.iter().position(|record| {
                record.owner_checkout_id == owner_checkout_id && record.step_id == step.step_id
            });
            let from = at.map(|at| file.levels[at].published.level);
            if from == Some(*level) {
                continue;
            }
            let seq = at.map_or(1, |at| file.levels[at].published.seq.saturating_add(1));
            let published = PublishedLevel {
                level: *level,
                since_ms: now_ms,
                seq,
            };
            match at {
                Some(at) => file.levels[at].published = published,
                None => file.levels.push(LevelRecord {
                    owner_checkout_id: owner_checkout_id.into(),
                    step_id: step.step_id.clone(),
                    published,
                }),
            }
            changes.push(LevelChange {
                step_id: step.step_id.clone(),
                from,
                to: *level,
                seq,
            });
        }
        if !changes.is_empty() || pruned {
            self.write_file(&file)?;
        }
        Ok(changes)
    }
}

/// HS2-EPRWB6: name every ticket of a step by the home site's connection id, as the
/// checked-in plan does.
fn shared_ids(target: &mut RunTarget, prerequisites: &mut [Prerequisite], sites: &ProjectSites) {
    map_ids(target, prerequisites, |site, id| {
        sites.shared_connection(site, id)
    });
}

/// HS2-EPRWB6: a checked-in step with every ticket named by this machine's id for
/// the site that names it.
fn localized(mut step: PlanStep, sites: &ProjectSites) -> PlanStep {
    map_ids(&mut step.target, &mut step.prerequisites, |site, id| {
        sites.local_connection(site, id)
    });
    step
}

fn map_ids(
    target: &mut RunTarget,
    prerequisites: &mut [Prerequisite],
    map: impl Fn(&str, &str) -> String,
) {
    target.connection_id = map(&target.target_id, &target.connection_id);
    for prerequisite in prerequisites {
        if let Prerequisite::Ticket {
            target_id,
            connection_id,
            ..
        } = prerequisite
        {
            *connection_id = map(target_id, connection_id);
        }
    }
}

/// The owner's definitions this machine kept before the plan was checked in.
fn legacy(file: &PlanFile, owner_checkout_id: &str) -> Vec<SharedStep> {
    file.steps
        .iter()
        .filter(|record| record.step.owner_checkout_id == owner_checkout_id)
        .map(|record| SharedStep::of(&record.step))
        .collect()
}

/// Every ticket the owner's steps work or require.
fn validate_update(target: &RunTarget, update: &TicketUpdate) -> Result<(), OrchestrationError> {
    validate_target(target)?;
    if let Some(seen) = &update.observed {
        validate_seen(seen)?;
    }
    if let Some(Some(down)) = &update.unreachable {
        valid_identifier(&down.reason)?;
    }
    Ok(())
}

/// Record one read in `file`: a read older than the stored one is ignored, and a
/// ticket no step of the owner names is not kept. Returns whether anything changed.
fn apply_observation(
    file: &mut PlanFile,
    owner_checkout_id: &str,
    steps: &[PlanStep],
    target: &RunTarget,
    update: TicketUpdate,
) -> bool {
    let key = ticket_key(target);
    if !named(steps).contains(&key) {
        return false;
    }
    let index = match file.tickets.iter().position(|record| {
        record.owner_checkout_id == owner_checkout_id && record.target == *target
    }) {
        Some(index) => index,
        None => {
            file.tickets.push(TicketRecord {
                owner_checkout_id: owner_checkout_id.into(),
                target: target.clone(),
                facts: TicketFacts::default(),
            });
            file.tickets.len() - 1
        }
    };
    let facts = &mut file.tickets[index].facts;
    let before = facts.clone();
    if let Some(seen) = update.observed
        && facts
            .observed
            .as_ref()
            .is_none_or(|stored| seen.at_ms >= stored.at_ms)
    {
        facts.observed = Some(seen);
    }
    match update.unreachable {
        // An outage keeps when it began; reporting it again changes nothing.
        Some(Some(down)) if facts.unreachable.is_none() => facts.unreachable = Some(down),
        Some(None) => facts.unreachable = None,
        _ => {}
    }
    *facts != before
}

/// HS2-2CR7H3: record one milestone read in `file`, as [`apply_observation`] does for
/// a ticket: an older read is ignored and a milestone no step requires is not kept.
fn apply_milestone_observation(
    file: &mut PlanFile,
    owner_checkout_id: &str,
    steps: &[PlanStep],
    key: &MilestoneKey,
    update: MilestoneUpdate,
) -> bool {
    if !named_milestones(steps).contains(key) {
        return false;
    }
    let index = match file.milestones.iter().position(|record| {
        record.owner_checkout_id == owner_checkout_id
            && (&record.target_id, &record.milestone_id) == (&key.0, &key.1)
    }) {
        Some(index) => index,
        None => {
            file.milestones.push(MilestoneRecord {
                owner_checkout_id: owner_checkout_id.into(),
                target_id: key.0.clone(),
                milestone_id: key.1.clone(),
                facts: MilestoneFacts::default(),
            });
            file.milestones.len() - 1
        }
    };
    let facts = &mut file.milestones[index].facts;
    let before = facts.clone();
    if let Some(seen) = update.observed
        && facts
            .observed
            .as_ref()
            .is_none_or(|stored| seen.at_ms >= stored.at_ms)
    {
        facts.observed = Some(seen);
    }
    match update.unreachable {
        Some(Some(down)) if facts.unreachable.is_none() => facts.unreachable = Some(down),
        Some(None) => facts.unreachable = None,
        _ => {}
    }
    *facts != before
}

/// HS2-2CR7H3: every milestone the steps require.
fn named_milestones(steps: &[PlanStep]) -> BTreeSet<MilestoneKey> {
    steps
        .iter()
        .flat_map(|step| {
            step.prerequisites
                .iter()
                .filter_map(Prerequisite::milestone_key)
        })
        .collect()
}

/// Every ticket the steps work or require.
fn named(steps: &[PlanStep]) -> BTreeSet<TicketKey> {
    steps
        .iter()
        .flat_map(|step| {
            step.prerequisites
                .iter()
                .filter_map(Prerequisite::ticket_key)
                .chain([ticket_key(&step.target)])
        })
        .collect()
}

/// HS2-YDY5HJ: forget this machine's reads of tickets the owner's steps no longer
/// name and its levels of steps that are gone, wherever they were removed. Returns
/// whether anything was forgotten.
fn prune(file: &mut PlanFile, owner_checkout_id: &str, steps: &[PlanStep]) -> bool {
    let keep = named(steps);
    let milestones = named_milestones(steps);
    let (tickets, levels, read) = (file.tickets.len(), file.levels.len(), file.milestones.len());
    file.milestones.retain(|record| {
        record.owner_checkout_id != owner_checkout_id
            || milestones.contains(&(record.target_id.clone(), record.milestone_id.clone()))
    });
    file.tickets.retain(|record| {
        record.owner_checkout_id != owner_checkout_id || keep.contains(&ticket_key(&record.target))
    });
    file.levels.retain(|record| {
        record.owner_checkout_id != owner_checkout_id
            || steps.iter().any(|step| step.step_id == record.step_id)
    });
    tickets != file.tickets.len() || levels != file.levels.len() || read != file.milestones.len()
}

fn valid_native(value: &str) -> Result<(), OrchestrationError> {
    if value.is_empty() || value.len() > MAX_NATIVE_ID_BYTES || value.chars().any(char::is_control)
    {
        return Err(OrchestrationError::Invalid("bounded native id required"));
    }
    Ok(())
}

fn validate_target(target: &RunTarget) -> Result<(), OrchestrationError> {
    valid_token(&target.target_id)?;
    valid_identifier(&target.connection_id)?;
    valid_native(&target.native_id)
}

fn validate_milestone_key(target_id: &str, milestone_id: &str) -> Result<(), OrchestrationError> {
    valid_token(target_id)?;
    if !hotsheet_model::is_milestone_id(milestone_id) {
        return Err(OrchestrationError::Invalid("milestone id required"));
    }
    Ok(())
}

fn validate_milestone_update(
    key: &MilestoneKey,
    update: &MilestoneUpdate,
) -> Result<(), OrchestrationError> {
    validate_milestone_key(&key.0, &key.1)?;
    if let Some(seen) = &update.observed {
        seen.validate()?;
    }
    if let Some(Some(down)) = &update.unreachable {
        valid_identifier(&down.reason)?;
    }
    Ok(())
}

fn validate_seen(seen: &TicketSeen) -> Result<(), OrchestrationError> {
    if seen.exists {
        valid_identifier(&seen.status)?;
    }
    if let Some(priority) = &seen.priority {
        valid_identifier(priority)?;
    }
    Ok(())
}

fn validate_step(step: &PlanStep) -> Result<(), OrchestrationError> {
    valid_token(&step.step_id)?;
    valid_identifier(&step.owner_checkout_id)?;
    valid_identifier(&step.ticket.connection_id)?;
    valid_native(&step.ticket.native_id)?;
    validate_target(&step.target)?;
    if let Some(actor) = &step.updated_by {
        valid_identifier(actor)?;
    }
    validate_needs(&step.resources, MAX_STEP_RESOURCES)?;
    if let Some(tool) = &step.tool {
        valid_identifier(tool)?;
    }
    if let Some(model) = &step.model {
        super::actions::valid_model(model)?;
    }
    // HS2-ZY4Z4G: stored only in their canonical form.
    if step.requirements.clone().normalized()? != step.requirements {
        return Err(OrchestrationError::Invalid(
            "step requirements must be normalized",
        ));
    }
    if step.prerequisites.len() > MAX_STEP_PLAN_PREREQUISITES {
        return Err(OrchestrationError::Invalid(
            "a step has at most 16 prerequisites",
        ));
    }
    for (index, prerequisite) in step.prerequisites.iter().enumerate() {
        match prerequisite {
            Prerequisite::Ticket {
                target_id,
                connection_id,
                native_id,
                commit,
                ..
            } => {
                valid_token(target_id)?;
                valid_identifier(connection_id)?;
                valid_native(native_id)?;
                if let Some(commit) = commit {
                    valid_commit(commit)?;
                }
                if prerequisite.ticket_key() == Some(ticket_key(&step.target)) {
                    return Err(OrchestrationError::Invalid(
                        "a step cannot require its own ticket",
                    ));
                }
            }
            Prerequisite::Validation { ticket, step_id } => {
                valid_identifier(&ticket.connection_id)?;
                valid_native(&ticket.native_id)?;
                valid_identifier(step_id)?;
            }
            Prerequisite::Milestone {
                target_id,
                milestone_id,
                rule,
                gates,
            } => {
                validate_milestone_key(target_id, milestone_id)?;
                // Stored in one form: gates for `members_finished` only.
                match (rule, gates) {
                    (MilestoneRule::MembersFinished, Some(_)) | (MilestoneRule::Closed, None) => {}
                    (MilestoneRule::MembersFinished, None) => {
                        return Err(OrchestrationError::Invalid(
                            "a members_finished milestone prerequisite names its gates",
                        ));
                    }
                    (MilestoneRule::Closed, Some(_)) => {
                        return Err(OrchestrationError::Invalid(
                            "gates apply to the members_finished milestone rule only",
                        ));
                    }
                }
            }
        }
        // One prerequisite per ticket, validation step or milestone, whatever else it says.
        let subject = |other: &Prerequisite| match other {
            Prerequisite::Ticket { .. } => (other.ticket_key(), None, None),
            Prerequisite::Validation { ticket, step_id } => {
                (None, Some((ticket.clone(), step_id.clone())), None)
            }
            Prerequisite::Milestone { .. } => (None, None, other.milestone_key()),
        };
        if step.prerequisites[..index]
            .iter()
            .any(|other| subject(other) == subject(prerequisite))
        {
            return Err(OrchestrationError::Invalid(
                "a prerequisite is named once per step",
            ));
        }
    }
    Ok(())
}
