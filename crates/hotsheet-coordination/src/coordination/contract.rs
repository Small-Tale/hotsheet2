//! Local session mailbox contract (HS2-76VMYG). Contains identifiers, never credentials.

use std::collections::BTreeMap;

use hotsheet_ticketing::TicketRef;
use serde::{Deserialize, Serialize};

/// The pool schema that first stores a code handoff's admitted completion operation
/// (HS2-H1CBM8). `HandoffEvidence` accepts unknown fields, so an executable that predates
/// it would silently drop the operation on rewrite; it refuses this schema instead.
pub const COMPLETION_ADMISSION_SCHEMA: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Integrator,
    Worker,
    /// Assignment authority independent of integration (HS2-TWZW7X); schema four only.
    Dispatcher,
}

/// Which role may reserve assignments. Exactly one is in force, so two assignment
/// authorities never coexist (HS2-TWZW7X). Every schema-three or older pool is
/// `Integrator`; only the live integrator's explicit switch persists `Dispatcher`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    #[default]
    Integrator,
    Dispatcher,
}

impl Authority {
    fn is_integrator(&self) -> bool {
        *self == Self::Integrator
    }
}

/// The integrator's published integration facts, which the dispatcher reads before every
/// reservation (HS2-TWZW7X). Stamped with the publishing integrator generation; a replaced
/// generation must republish before the dispatcher uses it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationReport {
    pub integrator: String,
    pub generation: String,
    /// Latest safe shipping base (full SHA) for new worker worktrees.
    pub base: String,
    /// Qualified tickets the integrator has blocked from new assignment.
    #[serde(default)]
    pub blocked: Vec<TicketRef>,
    /// Repository-relative path scopes held by serial integration or review work.
    #[serde(default)]
    pub in_flight: Vec<String>,
    /// Documents the integrator reviewed as section-addressable; schema five (HS2-YHYNJ6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub generation: String,
    pub expires_at: i64,
    pub return_route: ReturnRoute,
    /// Integration strategy of an integrator session (HS2-NEY1QH). Skipped at `serial`,
    /// so serial pools serialize exactly as before; any other value requires schema eight.
    #[serde(
        default,
        skip_serializing_if = "super::strategy::IntegrationStrategy::is_serial"
    )]
    pub strategy: super::strategy::IntegrationStrategy,
    /// A worker session's stated ticket preferences and request (HS2-6WFCZR). Skipped when
    /// empty, so sessions without preferences serialize exactly as before; any stated
    /// preference requires schema nine.
    #[serde(
        default,
        skip_serializing_if = "super::preferences::WorkerPreferences::is_empty"
    )]
    pub preferences: super::preferences::WorkerPreferences,
    /// The checkout root the registering process reported from its working directory
    /// (HS2-F27PB6). Advisory and unvalidated here: readers show it only after
    /// [`super::checkout_location`] proves it is this pool's repository or a linked
    /// worktree of it. Skipped when absent, so older readers ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "recipient", rename_all = "snake_case")]
pub enum ReturnRoute {
    NativeParent(String),
    Terminal(String),
    HumanRelay,
}

impl std::str::FromStr for ReturnRoute {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.split_once(':') {
            Some(("native", id)) if !id.trim().is_empty() => Ok(Self::NativeParent(id.into())),
            Some(("terminal", id)) if !id.trim().is_empty() => Ok(Self::Terminal(id.into())),
            None if raw == "human" => Ok(Self::HumanRelay),
            _ => Err("route must be native:<agent-id>, terminal:<connection-id>, or human".into()),
        }
    }
}

impl Session {
    pub fn live(&self, now: i64) -> bool {
        self.expires_at > now
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Offered,
    Accepted,
    Handoff,
    Verifying,
    Integrating,
    SuspendedIntegration,
    Ci,
    Done,
    Blocked,
}

/// Immutable assignment timeline. Older records have no entries and remain readable
/// (HS2-4273QB). A review return has its own event because it is a distinct blocked path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Offered,
    Accepted,
    Handoff,
    Verifying,
    Integrating,
    SuspendedIntegration,
    Ci,
    Done,
    Blocked,
    ReviewReturn,
}

impl From<Phase> for TransitionKind {
    fn from(phase: Phase) -> Self {
        match phase {
            Phase::Offered => Self::Offered,
            Phase::Accepted => Self::Accepted,
            Phase::Handoff => Self::Handoff,
            Phase::Verifying => Self::Verifying,
            Phase::Integrating => Self::Integrating,
            Phase::SuspendedIntegration => Self::SuspendedIntegration,
            Phase::Ci => Self::Ci,
            Phase::Done => Self::Done,
            Phase::Blocked => Self::Blocked,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionActor {
    pub role: Role,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentTransition {
    pub kind: TransitionKind,
    /// RFC 3339 instant from the mutation boundary, never reconstructed from ticket prose.
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<TransitionActor>,
}

/// Durable handoff proof. A findings note is scoped by its assignment's qualified
/// ticket and is checked again before the integrator completes it (HS2-A1F615).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HandoffEvidence {
    Code {
        commit: String,
        /// The managed completion operation the worker admitted while its exact claim was
        /// live (HS2-H1CBM8). Only pool schema ten holds it, so an older executable, which
        /// would drop the field on rewrite, refuses the pool instead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        completion_operation: Option<String>,
    },
    Findings {
        note_id: String,
    },
}

impl HandoffEvidence {
    /// The admitted completion operation of a code handoff (HS2-H1CBM8).
    pub fn completion_operation(&self) -> Option<&str> {
        match self {
            Self::Code {
                completion_operation,
                ..
            } => completion_operation.as_deref(),
            Self::Findings { .. } => None,
        }
    }
}

/// A failed required local gate pauses an already integrated, unpushed commit without
/// calling it CI or discarding the worker's source handoff (HS2-2D3099).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationSuspension {
    pub main_commit: String,
    pub prerequisite: TicketRef,
    pub failure_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed: Option<PrerequisiteGate>,
}

/// The verified prerequisite result that allowed the suspended integration to reenter
/// the exclusive main mutation fence. Kept after resume for recovery and audit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrerequisiteGate {
    pub main_commit: String,
    pub tree: String,
    pub evidence_note: String,
}

impl Phase {
    pub fn holds_worker(self) -> bool {
        matches!(self, Self::Offered | Self::Accepted)
    }

    pub fn pending(self) -> bool {
        self != Self::Done
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    /// Caller-generated operation id: retrying delivery never creates another assignment.
    pub id: String,
    pub worker: String,
    pub generation: String,
    pub ticket: TicketRef,
    pub slug: String,
    pub base: String,
    pub phase: Phase,
    /// Kept for version-one records and older code-handoff readers. Version two
    /// stores the typed outcome in `handoff` as well.
    pub commit: Option<String>,
    #[serde(default)]
    pub handoff: Option<HandoffEvidence>,
    pub return_route: ReturnRoute,
    #[serde(default)]
    pub recovery_note: Option<String>,
    /// Schema-six evidence; absent from every older assignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspension: Option<IntegrationSuspension>,
    /// Earlier completed suspension cycles, oldest first (HS2-2D3099).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suspension_history: Vec<IntegrationSuspension>,
    /// Declared repository-relative path scope (HS2-TWZW7X). Dispatcher reservations must
    /// declare one; empty for every legacy integrator assignment, so schema three is unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<AssignmentTransition>,
    /// Regular `## Coordination retirement` note on the assignment's closed ticket that
    /// retired this record to done (HS2-V9BXWF). Additive: absent from every other record,
    /// so older executables of the same schema still read the pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retirement_note: Option<String>,
    /// HS2-TRP2MJ: the absolute path of the worktree the worker does this assignment's
    /// work in, as it reported with `coordination worker --worktree`. Additive: absent
    /// from every older record, and an orchestrator then infers the worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// Tentative ordered intent. An operation id identifies one proposed placement,
/// never a reservation or ticket claim (HS2-XCMAVT).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextPlanEntry {
    pub operation: String,
    pub worker: String,
    pub generation: String,
    pub ticket: TicketRef,
    pub slug: String,
    #[serde(default)]
    pub priority_at_plan: Option<hotsheet_model::Priority>,
    #[serde(default)]
    pub updated_at_plan: Option<String>,
    #[serde(default)]
    pub scope: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEventKind {
    Replaced,
    Assigned,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanEvent {
    pub revision: u64,
    pub kind: PlanEventKind,
    /// A replacement includes the entire ordered plan; assignment consumes one operation.
    pub entries: Vec<NextPlanEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedTicket {
    pub entry: NextPlanEntry,
    /// Empty only when the selected local source is known dispatchable now.
    pub reasons: Vec<String>,
    /// HS2-J77XJA: dispatchable only provisionally, on a prerequisite awaiting CI.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub provisional: bool,
    /// HS2-P92BEM: handed-off commits of open prerequisites this row stacks on. Dispatch
    /// accepts it only from a base that contains each one (HS2-0H90R3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stacks_on: Vec<String>,
}

impl Assignment {
    pub fn record_transition(
        &mut self,
        kind: TransitionKind,
        at: time::OffsetDateTime,
        role: Role,
        id: &str,
    ) -> Result<(), time::error::Format> {
        self.transitions.push(AssignmentTransition {
            kind,
            at: at.format(&time::format_description::well_known::Rfc3339)?,
            actor: Some(TransitionActor {
                role,
                id: id.to_string(),
            }),
        });
        Ok(())
    }

    /// HS2-65ETRJ/HS2-AEBJYN: returned code and findings retain their original evidence.
    pub fn returned_for_review(&self) -> bool {
        self.phase == Phase::Blocked
            && (self.commit.is_some() || self.handoff.is_some())
            && self.recovery_note.is_some()
    }

    /// HS2-K3D6CP: the admitted completion operation this assignment gave up by leaving
    /// batch integration, which the caller retires on the ticket remote. Only a review
    /// return leaves for good: its correction is a new assignment with a new claim and
    /// operation. An abort, re-stage, invalidation or released hold returns the member to
    /// handoff to re-batch with the same operation, a red unstaged member can still
    /// finalize at a later green covering run, and `recover` only takes reservations, which
    /// carry no handoff.
    pub fn abandoned_admission(&self) -> Option<&str> {
        if self.returned_for_review() {
            self.handoff
                .as_ref()
                .and_then(HandoffEvidence::completion_operation)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub version: u32,
    pub project_id: String,
    pub source_id: String,
    pub revision: u64,
    pub integrator: Option<Session>,
    pub workers: BTreeMap<String, Session>,
    pub assignments: BTreeMap<String, Assignment>,
    /// Explicit terminal outcome, separate from an empty actionable queue.
    pub stopped: Option<String>,
    /// Schema-four fields (HS2-TWZW7X). Each is skipped at its default, so a legacy
    /// integrator-authority pool keeps serializing exactly as schema three.
    #[serde(default, skip_serializing_if = "Authority::is_integrator")]
    pub authority: Authority,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatcher: Option<Session>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration: Option<IntegrationReport>,
    /// Schema seven (HS2-XCMAVT). Older executables refuse the bumped schema.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_plan: Vec<NextPlanEntry>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub plan_revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_events: Vec<PlanEvent>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl State {
    pub fn new(project_id: String, source_id: String) -> Self {
        Self {
            version: 3,
            project_id,
            source_id,
            revision: 0,
            integrator: None,
            workers: BTreeMap::new(),
            assignments: BTreeMap::new(),
            stopped: None,
            authority: Authority::Integrator,
            dispatcher: None,
            integration: None,
            next_plan: Vec::new(),
            plan_revision: 0,
            plan_events: Vec::new(),
        }
    }

    pub fn active_assignment(&self, worker: &str) -> Option<&Assignment> {
        self.assignments
            .values()
            .find(|a| a.worker == worker && a.phase.holds_worker())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub ticket: TicketRef,
    pub slug: String,
    pub updated_at: String,
    pub phase: Option<hotsheet_model::StartedPhase>,
    pub blocked: bool,
    pub claimed_by: Option<String>,
    pub claim_expires_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub cursor: String,
    pub state: State,
    pub live_workers: Vec<String>,
    pub live_integrator: bool,
    /// HS2-TWZW7X. Defaults permit reading snapshots from older CLI executables.
    #[serde(default)]
    pub live_dispatcher: bool,
    /// Explicit reasons the assignment authority cannot reserve work now; never an
    /// empty-queue inference (HS2-TWZW7X).
    #[serde(default)]
    pub dispatch_blockers: Vec<String>,
    /// None means that this source requires its provider's query/event path.
    pub local_queue: Option<Vec<QueueEntry>>,
    /// Shared AI work scope; empty is unrestricted (HS2-T5E0XX).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub focused_milestones: Vec<String>,
    /// Open Up Next work outside this scope, including pending CI.
    #[serde(default)]
    pub excluded_queue_count: usize,
    pub queue_support: String,
    pub uncovered_sources: Vec<String>,
    /// `uncovered_sources`, one entry each with a name and reason (HS2-83KFB5). Default
    /// permits reading snapshots from older CLI executables.
    #[serde(default)]
    pub coverage_gaps: Vec<CoverageGap>,
    pub live_claims: Vec<LiveClaim>,
    /// Metadata-only implementation support, never remote availability or claim evidence.
    /// Default permits reading snapshots from older CLI executables (HS2-FG7ZMF).
    #[serde(default)]
    pub source_support: Vec<SourceSupport>,
    #[serde(default)]
    pub planned: Vec<PlannedTicket>,
    /// Non-done assignment ids whose selected-source ticket is closed (completed, verified,
    /// archived, deleted or moved). They are terminal for `finish` and
    /// `retire-finished`; the pool record itself is unchanged (HS2-V9BXWF).
    #[serde(default)]
    pub finished_assignments: Vec<String>,
    /// Closed code handoffs still awaiting default-branch evidence or a standing
    /// integration gate. This affects only the Workers projection (HS2-59B0Z3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_worker_shipping: Vec<String>,
    /// The live integrator's strategy, None without a live integrator (HS2-NEY1QH). The
    /// dispatcher reads it here. Default permits reading older snapshots.
    #[serde(default)]
    pub integration_strategy: Option<super::strategy::IntegrationStrategy>,
    /// Each preference-stating worker's candidates, idle reason and request check
    /// (HS2-6WFCZR). Default permits reading older snapshots.
    #[serde(default)]
    pub worker_matches: BTreeMap<String, super::preferences::WorkerMatch>,
    /// Ready tickets that no live idle worker's strict filters admit: the starvation signal
    /// (HS2-6WFCZR). Empty without a live idle worker.
    #[serde(default)]
    pub unmatched_tickets: Vec<String>,
    /// Currently unmatched tickets whose durable episode reached the configured delay (HS2-JXQJKR).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starving_tickets: Vec<super::starvation::StarvingTicket>,
    /// Local one-shot wake, deliberately not part of the public status wire format.
    #[serde(skip)]
    pub(crate) starvation_deadline: Option<i64>,
    #[serde(skip)]
    pub(crate) starvation_delay_seconds: u32,
    /// Batch ledger facts once any batch was opened (HS2-9G0M3V): effective strategy,
    /// circuit breaker and unfinished batches. Absent for every serial-only pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batches: Option<super::batch::BatchStatus>,
    /// Provisional assignments, their base and pending gates (HS2-2SJPCH). Absent for
    /// every pool that never reserved provisional work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speculation: Option<super::speculation::SpeculationStatus>,
    /// Pull requests still integrating under pr-review, and those with an unsynced
    /// webhook signal (HS2-SHA5NM). Absent for every pool that never opened one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_requests: Option<super::pull_request::PullRequestStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceConfiguration {
    Ready,
    Disabled,
    Missing,
    Invalid,
    Reconfigured,
}

/// Why one ticket source's workers, claims and assignments are absent from this view
/// (HS2-83KFB5). It never means ticket access failed or that a worker is known to be missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageGapReason {
    /// The provider has no coordination support by design (no native claims or events).
    Unsupported,
    /// Its configuration or metadata could not be read or validated now; it may recover.
    FailedRead,
    /// A source coordination could support that this pool does not observe.
    Unobserved,
}

/// One uncovered source, once, keyed by connection id with its human-readable name
/// (HS2-83KFB5). `details` are the metadata-only reason codes from [`SourceSupport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageGap {
    pub connection_id: String,
    pub name: String,
    pub provider: String,
    pub reason: CoverageGapReason,
    pub details: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSupport {
    pub connection_id: String,
    pub provider: String,
    pub configuration: SourceConfiguration,
    /// Canonical descriptor capabilities minus the host-dependent `write_behind`, which is always
    /// false here (HS2-15RTJ9); None means metadata could not be validated.
    pub capabilities: Option<hotsheet_ticketing::ProviderCapabilities>,
    /// Implemented reads only: does not prove credentials, reachability or queue contents.
    pub native_query: bool,
    pub evidence_read: bool,
    pub queue_observed: bool,
    pub claim_verification: bool,
    pub event_subscription: bool,
    pub reasons: Vec<String>,
    /// The label that marks an issue as Up Next in an external source: GitHub's `up-next`
    /// or the Jira source's configured label (HS2-W95F5Z). Omitted otherwise; an older
    /// report without it reads as None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_next_label: Option<String>,
}

impl hotsheet_ticketing::ProviderIdentity for SourceSupport {
    fn provider_name(&self) -> &str {
        &self.provider
    }
}

#[cfg(test)]
mod snapshot_compatibility_tests {
    use super::*;

    // Exact snapshot fields before HS2-FG7ZMF; persisted State is shared unchanged.
    #[derive(Serialize, Deserialize)]
    struct BeforeSourceSupport {
        cursor: String,
        state: State,
        live_workers: Vec<String>,
        live_integrator: bool,
        local_queue: Option<Vec<QueueEntry>>,
        queue_support: String,
        uncovered_sources: Vec<String>,
        live_claims: Vec<LiveClaim>,
    }

    #[test]
    fn hs2_fg7zmf_old_snapshot_consumer_preserves_all_legacy_fields_with_additive_report() {
        let (_root, c) = crate::coordination::tests::fixture();
        let current = c.snapshot(1_800_000_000).unwrap();
        let mut encoded = serde_json::to_value(&current).unwrap();
        assert!(!encoded["source_support"].as_array().unwrap().is_empty());
        let old: BeforeSourceSupport = serde_json::from_value(encoded.clone()).unwrap();
        // Additive reports, including dispatcher and next-plan fields, are all an old reader drops.
        for field in [
            "source_support",
            "live_dispatcher",
            "dispatch_blockers",
            "planned",
            "finished_assignments",
            "integration_strategy",
            "worker_matches",
            "unmatched_tickets",
            "coverage_gaps",
            "focused_milestones",
            "excluded_queue_count",
        ] {
            encoded.as_object_mut().unwrap().remove(field);
        }
        assert_eq!(serde_json::to_value(old).unwrap(), encoded);
        assert_eq!(current.state.version, 3);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiveClaim {
    pub ticket: TicketRef,
    pub worker: String,
    pub expires_at: i64,
    /// Ticket phase and worker ETA belong to the authoritative claim snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_phase: Option<hotsheet_model::StartedPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_at: Option<String>,
}

pub struct WaitRequest {
    pub role: Role,
    pub id: String,
    pub generation: String,
    pub lease_seconds: i64,
    pub return_route: ReturnRoute,
    pub after: Option<String>,
    /// Integrator strategy selection; the default keeps a renewal's recorded strategy or
    /// registers `serial` (HS2-NEY1QH).
    pub strategy: super::strategy::StrategyRequest,
    /// Worker preference statement; the default keeps a renewal's recorded preferences
    /// (HS2-6WFCZR).
    pub preferences: super::preferences::PreferenceRequest,
}
