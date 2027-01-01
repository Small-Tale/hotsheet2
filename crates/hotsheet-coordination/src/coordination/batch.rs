//! Batch integration (HS2-9G0M3V): several reviewed code handoffs integrate together, pass
//! one smoke gate, reach `main` in one push and are tested together by one CI run.
//!
//! The batch ledger lives beside the pool in `batches.json` and is read and written under
//! the pool's `state.lock`. It needs no pool schema bump:
//!
//! - a batch integrator session already persists pool schema eight, which every artifact
//!   without integration strategies refuses;
//! - only batch commands create the ledger, so serial pools never have one;
//! - the ledger has its own `version`, and this executable refuses any other.
//!
//! Every batch transition is idempotent by batch id, so replaying a command repairs a write
//! interrupted between the two files.
//!
//! ci-staged batches (HS2-GT57BQ, `batch_staged.rs`) add a `staging` record and three
//! states. A ledger holding one is written as version two, which a batch-only executable
//! refuses.
//!
//! Managed completion intents (HS2-Q0SN8S, `batch_replay.rs`) add a member's
//! `completion_operation`. A ledger holding one is written as version three, which older
//! executables refuse, so none of them can drop the intent on a rewrite.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::scope::scopes_overlap;
use super::strategy::CircuitBreaker;
use super::*;

/// The ledger file in the coordination directory.
pub const LEDGER_FILE: &str = "batches.json";
/// The newest ledger version this executable reads and writes. Version two adds staged
/// batches (HS2-GT57BQ), version three members' completion intents (HS2-Q0SN8S) and version
/// four release train departures (HS2-RCKZSE); a ledger is written at the lowest version that
/// holds its contents.
pub const LEDGER_VERSION: u32 = LEDGER_VERSION_TRAIN;
/// The version of a ledger that records a release train departure or a promotion's train
/// (HS2-RCKZSE).
pub const LEDGER_VERSION_TRAIN: u32 = 4;
/// The version of a ledger that holds a member's completion intent (HS2-Q0SN8S).
pub const LEDGER_VERSION_COMPLETION: u32 = 3;
/// The version of a ledger that holds a staged batch but no completion intent (HS2-GT57BQ).
pub const LEDGER_VERSION_STAGED: u32 = 2;
/// The version of a ledger that holds no staged batch (HS2-9G0M3V).
pub const LEDGER_VERSION_UNSTAGED: u32 = 1;
const MAX_ID_CHARS: usize = 128;
pub(super) const MAX_REASON_CHARS: usize = 500;

/// Every batch this pool has opened, plus the circuit breaker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchLedger {
    pub version: u32,
    #[serde(default)]
    pub batches: BTreeMap<String, BatchManifest>,
    #[serde(default)]
    pub breaker: BreakerState,
    /// Commanded release train departures (HS2-RCKZSE), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub train_departures: Vec<super::release_train::TrainDeparture>,
}

impl Default for BatchLedger {
    fn default() -> Self {
        Self {
            version: LEDGER_VERSION_UNSTAGED,
            batches: BTreeMap::new(),
            breaker: BreakerState::default(),
            train_departures: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchState {
    /// Members are integrating on local `main`; nothing is pushed yet.
    Integrating,
    /// The smoke gate or integration failed before push; members returned to handoff.
    Aborted,
    /// Pushed once; the covering CI run decides the batch.
    Ci,
    Green,
    Red,
    /// ci-staged: `main` fast-forwarded to this batch's green staged SHA or a green
    /// descendant's (HS2-GT57BQ).
    Promoted,
    /// ci-staged: withdrawn from staging (red with follow-ups, stale or abandoned); every
    /// member returned to handoff for a new batch.
    Restaged,
    /// ci-staged: stacked above a batch that went red or was re-staged; every member
    /// returned to handoff.
    Invalidated,
}

impl BatchState {
    /// Whether this batch gave its members back, so they may join another batch.
    pub fn released(self) -> bool {
        matches!(self, Self::Aborted | Self::Restaged | Self::Invalidated)
    }
}

impl std::fmt::Display for BatchState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Integrating => "integrating",
            Self::Aborted => "aborted",
            Self::Ci => "ci",
            Self::Green => "green",
            Self::Red => "red",
            Self::Promoted => "promoted",
            Self::Restaged => "restaged",
            Self::Invalidated => "invalidated",
        })
    }
}

/// The batch manifest: its tickets, source and shipping SHAs, smoke checks and CI result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchManifest {
    pub id: String,
    pub integrator: String,
    pub generation: String,
    pub state: BatchState,
    /// Unix seconds.
    pub opened_at: i64,
    /// Members in integration order (priority, then handoff time).
    pub tickets: Vec<BatchTicket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub smoke_checks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pushed_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concluded_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abort_reason: Option<String>,
    /// Red only: the attribution ran and `failures` lists every failure the batch caused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub attributed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<BatchFailure>,
    /// ci-staged only (HS2-GT57BQ): where the batch was staged and what became of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staging: Option<StagedBatch>,
}

/// A ci-staged batch's integration-branch facts (HS2-GT57BQ). `main_commit` stays empty
/// until promotion, then holds the exact main SHA that contains this batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedBatch {
    /// The integration branch the batch was pushed to.
    pub branch: String,
    /// The commit the batch was built on: remote `main`, or its parent's staged commit.
    pub base_commit: String,
    /// The staged batch this one stacks on while that one is still in CI or unpromoted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The exact integration-branch SHA CI tests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged_commit: Option<String>,
    /// Green because a descendant's run passed on a tip that contains this batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implied_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_at: Option<i64>,
    /// The red or re-staged ancestor that invalidated this batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalidated_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restage_reason: Option<String>,
    /// Members held back from re-staging as suspects until review-returned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
    /// Holds the integrator released after finding the suspect innocent (HS2-2N6CZ2).
    /// `held` keeps the original holds, so a repeated re-stage stays idempotent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released: Vec<HoldRelease>,
    /// The release train this batch departed on (HS2-RCKZSE).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub train: Option<String>,
}

impl StagedBatch {
    /// Whether `assignment` is still held: held at re-stage and not since released.
    pub fn holds(&self, assignment: &str) -> bool {
        self.held.iter().any(|held| held == assignment)
            && !self
                .released
                .iter()
                .any(|release| release.assignment == assignment)
    }
}

/// A recorded release of one held suspect (HS2-2N6CZ2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldRelease {
    pub assignment: String,
    pub reason: String,
    pub integrator: String,
    pub released_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchTicket {
    pub assignment: String,
    pub ticket: TicketRef,
    pub slug: String,
    pub source_commit: String,
    /// Declared scope plus the commit's changed paths, used for conflict exclusion.
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shipping_commits: Vec<String>,
    /// The managed completion operation the worker admitted at handoff, before releasing its
    /// claim (HS2-Q0SN8S, maintainer choice A). Batch green or staged promotion finalizes it,
    /// and replay rebuilds the member's completion from its receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_operation: Option<String>,
}

/// One failure of a red batch run and the follow-up bug that records it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchFailure {
    /// The HS2-HAHX20 attribution key (run and failure identity).
    pub key: String,
    /// Slug of the follow-up bug.
    pub follow_up: String,
    /// Qualified follow-up ticket when it is in the selected local store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up_ticket: Option<TicketRef>,
    /// Batch ticket slugs the follow-up is linked to as suspects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suspects: Vec<String>,
}

/// Falls back to serial when batch CI stays red too long (HS2-9G0M3V, HS2-GT57BQ).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakerState {
    #[serde(default)]
    pub consecutive_red: u32,
    /// Unix seconds of the first red batch since the breaker last received green evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_since: Option<i64>,
    /// The newest red batch pushed to main, which a main recovery run must cover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_red_main: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tripped: Option<BreakerTrip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered: Option<BreakerRecovery>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakerTrip {
    pub at: i64,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakerRecovery {
    pub at: i64,
    pub run: String,
    pub main_commit: String,
    pub tripped_at: i64,
}

impl BatchLedger {
    /// Whether any member records a managed completion operation (HS2-Q0SN8S).
    /// Whether the ledger holds release train facts, which need version four (HS2-RCKZSE).
    pub fn holds_train(&self) -> bool {
        !self.train_departures.is_empty()
            || self
                .batches
                .values()
                .any(|batch| batch.staging.as_ref().is_some_and(|s| s.train.is_some()))
    }

    pub fn holds_completion_intent(&self) -> bool {
        self.batches
            .values()
            .flat_map(|batch| &batch.tickets)
            .any(|member| member.completion_operation.is_some())
    }

    fn red_minutes(elapsed: i64) -> String {
        let minutes = elapsed.max(0) / 60;
        if minutes == 1 {
            "1 minute".into()
        } else {
            format!("{minutes} minutes")
        }
    }

    /// The existing ledger tracks one interval across both branches. Restaging keeps
    /// an attributed red batch's conclusion, so it remains evidence for that interval.
    fn describe_red_interval(&self, through: i64, duration: &str) -> String {
        let breaker = &self.breaker;
        if breaker.last_red_main.is_none() {
            return format!("staged validation has been red for {duration}");
        }
        if self.version == LEDGER_VERSION_UNSTAGED || breaker.consecutive_red == 1 {
            return format!("main CI has been red for {duration}");
        }
        let (main, staged) = self
            .batches
            .values()
            .filter(|batch| {
                batch.concluded_at.is_some_and(|at| {
                    breaker
                        .red_since
                        .is_some_and(|since| since <= at && at <= through)
                }) && (batch.state == BatchState::Red
                    || (batch.state == BatchState::Restaged && batch.attributed))
            })
            .fold((0, 0), |(main, staged), batch| {
                if batch.staging.is_some() {
                    (main, staged + 1)
                } else {
                    (main + 1, staged)
                }
            });
        if main > 0 && main + staged == breaker.consecutive_red {
            if staged == 0 {
                return format!("main CI has been red for {duration}");
            }
            return format!(
                "the overall batch CI red interval spans {duration} (staged validation and main CI)"
            );
        }
        // Do not infer a branch-specific interval from incomplete or ambiguous history.
        format!("the overall batch CI red interval spans {duration}")
    }

    /// Correct the old elapsed-time wording at read time, retaining the stored trip.
    pub fn breaker_report(&self) -> BreakerState {
        let mut breaker = self.breaker.clone();
        if let Some(trip) = &mut breaker.tripped
            && let Some(duration) = trip.reason.strip_prefix("main has been red for ")
        {
            trip.reason = self.describe_red_interval(trip.at, duration);
        }
        breaker
    }

    /// Trip when either threshold is reached. Returns the reason when this call tripped it.
    fn evaluate_breaker(&mut self, now: i64, limits: CircuitBreaker) -> Option<String> {
        if self.breaker.tripped.is_some() {
            return None;
        }
        let elapsed = self
            .breaker
            .red_since
            .map(|since| now.saturating_sub(since));
        let reason = if self.breaker.consecutive_red >= limits.max_red_batches {
            let mut reason = format!(
                "{} consecutive red batches reached the limit of {}",
                self.breaker.consecutive_red, limits.max_red_batches
            );
            if let Some(elapsed) = elapsed {
                let interval = self.describe_red_interval(now, &Self::red_minutes(elapsed));
                reason.push_str(&format!(". {interval}"));
            }
            reason
        } else if let Some(elapsed) = elapsed
            && elapsed >= i64::from(limits.max_red_minutes) * 60
        {
            self.describe_red_interval(
                now,
                &format!(
                    "{}, reaching the limit of {}",
                    Self::red_minutes(elapsed),
                    limits.max_red_minutes
                ),
            )
        } else {
            return None;
        };
        self.breaker.tripped = Some(BreakerTrip {
            at: now,
            reason: reason.clone(),
        });
        Some(reason)
    }

    /// Count a red batch. `main_commit` is the red commit pushed to main; a red staged
    /// batch (HS2-GT57BQ) left main untouched and passes `None`.
    pub(super) fn record_red(
        &mut self,
        now: i64,
        main_commit: Option<&str>,
        limits: CircuitBreaker,
    ) -> Option<String> {
        self.breaker.consecutive_red += 1;
        self.breaker.red_since.get_or_insert(now);
        if let Some(main_commit) = main_commit {
            self.breaker.last_red_main = Some(main_commit.to_owned());
        }
        self.evaluate_breaker(now, limits)
    }
}

impl BreakerState {
    pub(super) fn record_green(&mut self, now: i64, run: &str, main_commit: &str) {
        self.consecutive_red = 0;
        self.red_since = None;
        self.last_red_main = None;
        if let Some(trip) = self.tripped.take() {
            self.recovered = Some(BreakerRecovery {
                at: now,
                run: run.to_owned(),
                main_commit: main_commit.to_owned(),
                tripped_at: trip.at,
            });
        }
    }
}

impl BatchManifest {
    pub fn member(&self, assignment: &str) -> bool {
        self.tickets.iter().any(|t| t.assignment == assignment)
    }

    pub(super) fn assignments(&self) -> Vec<&str> {
        self.tickets.iter().map(|t| t.assignment.as_str()).collect()
    }

    /// Whether this batch's tickets may complete: green, or red with a recorded follow-up
    /// for every failure the batch caused.
    pub fn completable(&self) -> Result<(), CoordinationError> {
        if self.staging.is_some() {
            // HS2-GT57BQ: a staged ticket is on main only after promotion.
            return match self.state {
                BatchState::Promoted => Ok(()),
                BatchState::Red => Err(CoordinationError::Conflict(format!(
                    "staged batch {} is red and never reached main; record its follow-ups, re-stage it and integrate the members again",
                    self.id
                ))),
                state => Err(CoordinationError::Conflict(format!(
                    "staged batch {} is {state}; its tickets complete only after main is promoted to it",
                    self.id
                ))),
            };
        }
        match self.state {
            BatchState::Green => Ok(()),
            BatchState::Red if self.attributed && !self.failures.is_empty() => Ok(()),
            BatchState::Red => Err(CoordinationError::Conflict(format!(
                "batch {} is red; run CI failure attribution and record a follow-up for each failure with batch-follow-ups before completing its tickets",
                self.id
            ))),
            state => Err(CoordinationError::Conflict(format!(
                "batch {} is {state}; its tickets complete only after its CI result",
                self.id
            ))),
        }
    }
}

impl BatchLedger {
    /// The batch that holds the integration unit: integrating, or pushed and awaiting CI.
    /// A staged batch in CI holds it only for a strategy that does not stage
    /// (HS2-GT57BQ); under ci-staged the next batch may stack on it.
    pub fn open_batch(&self) -> Option<&BatchManifest> {
        self.open_batch_for(false)
    }

    pub(super) fn open_batch_for(&self, staged: bool) -> Option<&BatchManifest> {
        self.batches.values().find(|b| match b.staging {
            None => matches!(b.state, BatchState::Integrating | BatchState::Ci),
            Some(_) => {
                b.state == BatchState::Integrating
                    || (!staged
                        && matches!(
                            b.state,
                            BatchState::Ci | BatchState::Green | BatchState::Red
                        ))
            }
        })
    }

    /// The batch an assignment belongs to; an aborted, re-staged or invalidated batch
    /// returned its members.
    pub fn batch_of(&self, assignment: &str) -> Option<&BatchManifest> {
        self.batches
            .values()
            .find(|b| !b.state.released() && b.member(assignment))
    }
}

/// A ready handoff the integrator may batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BatchCandidate {
    pub assignment: String,
    pub ticket: TicketRef,
    pub slug: String,
    /// Higher integrates first.
    pub priority_rank: u8,
    /// RFC 3339 instant of the handoff transition; empty sorts first.
    pub handoff_at: String,
    pub paths: Vec<String>,
    /// Why this handoff cannot join a batch now, for example a live claim.
    pub blocker: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeferredCandidate {
    pub assignment: String,
    pub slug: String,
    pub reason: String,
}

/// A proposed batch: members in integration order, and what waits for a later batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BatchPlan {
    pub selected: Vec<BatchCandidate>,
    pub deferred: Vec<DeferredCandidate>,
}

/// Higher for a more urgent ticket priority.
pub fn priority_rank(priority: hotsheet_model::Priority) -> u8 {
    match priority {
        hotsheet_model::Priority::Highest => 4,
        hotsheet_model::Priority::High => 3,
        hotsheet_model::Priority::Default => 2,
        hotsheet_model::Priority::Low => 1,
        hotsheet_model::Priority::Lowest => 0,
    }
}

/// Choose non-conflicting handoffs in a stable order: priority, then handoff time, then
/// assignment id. A handoff whose paths overlap an earlier selection waits for the next
/// batch; so does one with a blocker, no changed paths, or beyond `max`.
pub fn select_batch(mut candidates: Vec<BatchCandidate>, max: Option<usize>) -> BatchPlan {
    candidates.sort_by(|a, b| {
        b.priority_rank
            .cmp(&a.priority_rank)
            .then_with(|| a.handoff_at.cmp(&b.handoff_at))
            .then_with(|| a.assignment.cmp(&b.assignment))
    });
    let mut plan = BatchPlan {
        selected: Vec::new(),
        deferred: Vec::new(),
    };
    for candidate in candidates {
        let defer = |plan: &mut BatchPlan, reason: String| {
            plan.deferred.push(DeferredCandidate {
                assignment: candidate.assignment.clone(),
                slug: candidate.slug.clone(),
                reason,
            });
        };
        if let Some(blocker) = &candidate.blocker {
            defer(&mut plan, blocker.clone());
            continue;
        }
        if candidate.paths.is_empty() {
            defer(&mut plan, "the handoff changes no paths".into());
            continue;
        }
        if let Some(reason) = plan
            .selected
            .iter()
            .find(|selected| paths_overlap(&selected.paths, &candidate.paths))
            .map(|other| {
                format!(
                    "its paths overlap {} ({}); integrate it in a later batch",
                    other.slug, other.assignment
                )
            })
        {
            defer(&mut plan, reason);
            continue;
        }
        if max.is_some_and(|max| plan.selected.len() >= max) {
            defer(&mut plan, "the batch is full".into());
            continue;
        }
        plan.selected.push(candidate);
    }
    plan
}

fn paths_overlap(left: &[String], right: &[String]) -> bool {
    left.iter()
        .any(|l| right.iter().any(|r| scopes_overlap(l, r)))
}

pub(super) fn valid_id(kind: &str, id: &str) -> std::result::Result<(), CoordinationError> {
    if !id.is_empty()
        && id.chars().count() <= MAX_ID_CHARS
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        Ok(())
    } else {
        Err(CoordinationError::Invalid(format!(
            "{kind} must be 1-{MAX_ID_CHARS} ASCII letters, digits, '-', '_', '.' or ':'"
        )))
    }
}

/// What a recorded CI result did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BatchResultReport {
    pub batch: BatchManifest,
    pub breaker: BreakerState,
    /// Set when this result tripped the circuit breaker: relay it to the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify: Option<String>,
}

/// Batch facts the pool snapshot reports (HS2-9G0M3V). Present once a ledger exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchStatus {
    /// `serial` while the circuit breaker is tripped, else the integrator's strategy.
    pub effective_strategy: IntegrationStrategy,
    pub breaker: BreakerState,
    /// Batches whose tickets are not all done: open, pushed, or concluded but uncompleted.
    pub active: Vec<BatchManifest>,
    /// ci-staged summary once a staged batch exists (HS2-GT57BQ).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staging: Option<super::batch_staged::StagingStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cadence: Option<super::batch_staged::CadenceStatus>,
    /// The release train, when the effective strategy has one (HS2-RCKZSE).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub train: Option<super::release_train::TrainStatus>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum BatchConclusion {
    Success,
    Failure,
}

#[derive(Debug, thiserror::Error)]
enum BatchLedgerFormatError {
    #[error("invalid batch ledger: {0}")]
    Decode(String),
    #[error("batch ledger version {0} is not supported by this executable")]
    UnsupportedVersion(u32),
    #[error("batch ledger version {0} cannot hold staged batches")]
    UnexpectedStaging(u32),
    #[error("batch ledger version {0} cannot hold completion intents")]
    UnexpectedCompletionIntent(u32),
    #[error("batch ledger version {0} cannot hold release train departures")]
    UnexpectedTrain(u32),
}

impl From<BatchLedgerFormatError> for CoordinationError {
    fn from(error: BatchLedgerFormatError) -> Self {
        let message = error.to_string();
        match error {
            BatchLedgerFormatError::UnsupportedVersion(_) => Self::UnsupportedVersion(message),
            BatchLedgerFormatError::Decode(_)
            | BatchLedgerFormatError::UnexpectedStaging(_)
            | BatchLedgerFormatError::UnexpectedCompletionIntent(_)
            | BatchLedgerFormatError::UnexpectedTrain(_) => Self::Corrupt(message),
        }
    }
}

impl Coordinator {
    fn ledger_path(&self) -> PathBuf {
        self.directory.join(LEDGER_FILE)
    }

    fn read_ledger(
        path: &Path,
        map_format: fn(BatchLedgerFormatError) -> CoordinationError,
    ) -> Result<BatchLedger, CoordinationError> {
        match fs::read(path) {
            Ok(bytes) => Self::decode_ledger(&bytes, map_format),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(BatchLedger::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Decode a ledger carried from another host (HS2-Z24GMK) with the same version and
    /// content checks as the pool's own file. A malformed file is `corrupt` and a newer
    /// or inconsistent version `unsupported_version` or `corrupt`, as in explicit recovery.
    pub fn decode_carried_ledger(bytes: &[u8]) -> Result<BatchLedger, CoordinationError> {
        Self::decode_ledger(bytes, CoordinationError::from)
    }

    fn decode_ledger(
        bytes: &[u8],
        map_format: fn(BatchLedgerFormatError) -> CoordinationError,
    ) -> Result<BatchLedger, CoordinationError> {
        let ledger = serde_json::from_slice::<BatchLedger>(bytes)
            .map_err(|error| map_format(BatchLedgerFormatError::Decode(error.to_string())))?;
        if !(LEDGER_VERSION_UNSTAGED..=LEDGER_VERSION).contains(&ledger.version) {
            return Err(map_format(BatchLedgerFormatError::UnsupportedVersion(
                ledger.version,
            )));
        }
        if ledger.version < LEDGER_VERSION_STAGED
            && ledger.batches.values().any(|b| b.staging.is_some())
        {
            return Err(map_format(BatchLedgerFormatError::UnexpectedStaging(
                ledger.version,
            )));
        }
        if ledger.version < LEDGER_VERSION_COMPLETION && ledger.holds_completion_intent() {
            return Err(map_format(
                BatchLedgerFormatError::UnexpectedCompletionIntent(ledger.version),
            ));
        }
        if ledger.version < LEDGER_VERSION_TRAIN && ledger.holds_train() {
            return Err(map_format(BatchLedgerFormatError::UnexpectedTrain(
                ledger.version,
            )));
        }
        Ok(ledger)
    }

    /// Change the pool and the batch ledger under one lock. The ledger is written only
    /// when it changed, so serial pools never create it.
    pub(super) fn change_batches<T>(
        &self,
        update: impl FnOnce(&mut State, &mut BatchLedger) -> Result<T, CoordinationError>,
    ) -> Result<T, CoordinationError> {
        self.change_batch_transaction(update, Self::batch_format_conflict)
    }

    /// Keep the established Worker snapshot and ordinary batch refusal. Explicit
    /// recovery gives operators a more specific decode or upgrade code.
    fn batch_format_conflict(error: BatchLedgerFormatError) -> CoordinationError {
        CoordinationError::Conflict(error.to_string())
    }

    fn change_batch_transaction<T>(
        &self,
        update: impl FnOnce(&mut State, &mut BatchLedger) -> Result<T, CoordinationError>,
        map_format: fn(BatchLedgerFormatError) -> CoordinationError,
    ) -> Result<T, CoordinationError> {
        let path = self.ledger_path();
        self.change_transaction(|state| {
            let mut ledger = Self::read_ledger(&path, map_format)?;
            let before = ledger.clone();
            let result = update(state, &mut ledger)?;
            // A completion intent needs a reader that keeps it (HS2-Q0SN8S).
            if ledger.holds_completion_intent() {
                ledger.version = ledger.version.max(LEDGER_VERSION_COMPLETION);
            }
            // A release train departure needs a reader that keeps it (HS2-RCKZSE).
            if ledger.holds_train() {
                ledger.version = ledger.version.max(LEDGER_VERSION_TRAIN);
            }
            if ledger != before {
                self.persist_pool_json(&ledger, &path)?;
            }
            Ok(result)
        })
    }

    /// The batch ledger, or `None` when no batch was ever opened in this pool.
    pub fn batch_ledger(&self) -> Result<Option<BatchLedger>, CoordinationError> {
        let path = self.ledger_path();
        self.change_transaction(|_| {
            if path.exists() {
                Ok(Some(Self::read_ledger(&path, Self::batch_format_conflict)?))
            } else {
                Ok(None)
            }
        })
    }

    pub(super) fn batch_status(state: &State, ledger: &BatchLedger) -> BatchStatus {
        let active_strategy = Self::active_strategy(state);
        let effective_strategy =
            if active_strategy.rules().batch_integration && ledger.breaker.tripped.is_some() {
                IntegrationStrategy::Serial
            } else {
                active_strategy
            };
        BatchStatus {
            effective_strategy,
            breaker: ledger.breaker_report(),
            staging: super::batch_staged::staging_status(state, ledger),
            cadence: None,
            train: None,
            active: ledger
                .batches
                .values()
                .filter(|b| !b.state.released())
                .filter(|b| {
                    b.tickets.iter().any(|t| {
                        state
                            .assignments
                            .get(&t.assignment)
                            .is_none_or(|a| a.phase != Phase::Done)
                    })
                })
                .cloned()
                .collect(),
        }
    }

    pub(super) fn batch_integrator(
        state: &State,
        id: &str,
        generation: &str,
        now: i64,
    ) -> Result<(), CoordinationError> {
        Self::integrator(state, id, generation, now)?;
        let strategy = Self::active_strategy(state);
        if strategy.rules().batch_integration {
            Ok(())
        } else {
            Err(CoordinationError::Conflict(format!(
                "batch integration requires an integrator session registered with the batch strategy; this session runs {strategy}"
            )))
        }
    }

    pub(super) fn move_member(
        state: &mut State,
        integrator: &str,
        assignment: &str,
        from: Phase,
        to: Phase,
    ) -> Result<(), CoordinationError> {
        let a = state.assignments.get_mut(assignment).ok_or_else(|| {
            CoordinationError::Conflict(format!("unknown assignment {assignment}"))
        })?;
        if a.phase == to {
            return Ok(());
        }
        if a.phase != from {
            return Err(CoordinationError::Conflict(format!(
                "batch member {assignment} is {:?}, not {:?}",
                a.phase, from
            )));
        }
        a.phase = to;
        a.record_transition(
            to.into(),
            time::OffsetDateTime::now_utc(),
            Role::Integrator,
            integrator,
        )
        .map_err(|error| CoordinationError::Conflict(error.to_string()))
    }

    /// Open a batch: every member moves from handoff to integrating atomically. Refused
    /// while another integration unit is open or the circuit breaker is tripped. A
    /// tripped breaker found here by elapsed time is recorded before refusing.
    #[allow(clippy::too_many_arguments)] // HS2-9G0M3V: one fenced transition, every input explicit.
    pub fn batch_open(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        batch_id: &str,
        members: Vec<(String, Vec<String>)>,
        limits: CircuitBreaker,
    ) -> Result<BatchManifest, CoordinationError> {
        self.batch_open_unit(integrator, generation, now, batch_id, members, limits, None)
    }

    /// [`Self::batch_open`] for every strategy: `staging` is required exactly when the
    /// session runs ci-staged (HS2-GT57BQ).
    #[allow(clippy::too_many_arguments)] // HS2-GT57BQ: one fenced transition, every input explicit.
    pub(super) fn batch_open_unit(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        batch_id: &str,
        members: Vec<(String, Vec<String>)>,
        limits: CircuitBreaker,
        staging: Option<super::batch_staged::StagingOpen>,
    ) -> Result<BatchManifest, CoordinationError> {
        valid_id("batch id", batch_id)?;
        if members.is_empty() {
            return Err(CoordinationError::Conflict(
                "a batch needs at least one handoff".into(),
            ));
        }
        let outcome = self.change_batches(|state, ledger| {
            Self::batch_integrator(state, integrator, generation, now)?;
            let staged = Self::active_strategy(state).rules().staged_integration;
            ensure_coordination!(
                staged == staging.is_some(),
                CoordinationError::Conflict(if staged {
                    "a ci-staged batch needs its staging branch and remote main base"
                } else {
                    "only a ci-staged integrator stages a batch"
                }
                .into())
            );
            let requested: Vec<&str> = members.iter().map(|(a, _)| a.as_str()).collect();
            if let Some(existing) = ledger.batches.get(batch_id) {
                ensure_coordination!(
                    existing.state == BatchState::Integrating && existing.assignments() == requested,
                    CoordinationError::Conflict(format!(
                        "batch id {batch_id} already records a different or later batch"
                    ))
                );
                for member in &requested {
                    Self::move_member(state, integrator, member, Phase::Handoff, Phase::Integrating)?;
                }
                return Ok(Ok(existing.clone()));
            }
            if let Some(reason) = ledger.evaluate_breaker(now, limits) {
                // Persist a newly discovered trip before reporting the refusal.
                return Ok(Err(reason));
            }
            if let Some(trip) = ledger.breaker_report().tripped {
                return Ok(Err(trip.reason));
            }
            if let Some(open) = ledger.open_batch_for(staged) {
                return Err(CoordinationError::Conflict(format!(
                    "batch {} is {}; record its push or abort it before opening another",
                    open.id,
                    open.state
                )));
            }
            // HS2-GT57BQ: stack on the newest staged tip, never over a red batch or a held
            // suspect.
            let staged_batch = staging
                .as_ref()
                .map(|open| Self::staged_open_rule(ledger, &requested, open))
                .transpose()?;
            let distinct: BTreeSet<&str> = requested.iter().copied().collect();
            ensure_coordination!(
                distinct.len() == requested.len(),
                CoordinationError::Conflict("a batch lists each handoff once".into())
            );
            ensure_coordination!(
                !state.assignments.values().any(|a| matches!(
                    a.phase,
                    Phase::Integrating | Phase::Verifying | Phase::SuspendedIntegration
                )),
                CoordinationError::Conflict(
                    "another ticket is integrating or verifying; finish it before opening a batch".into()
                )
            );
            // HS2-CK4S3F: a batch member is integrated, so provisional work passes the same
            // integration rule as `mark --phase integrating`. A pool without a speculation
            // ledger is not read here at all.
            if let Some(speculation) = self.speculation_ledger_locked()? {
                for member in &requested {
                    speculation.integration_rule(member)?;
                }
            }
            let mut tickets = Vec::with_capacity(members.len());
            for (assignment, paths) in &members {
                let a = state
                    .assignments
                    .get(assignment)
                    .ok_or_else(|| CoordinationError::Conflict(format!("unknown assignment {assignment}")))?;
                ensure_coordination!(
                    a.phase == Phase::Handoff && !a.returned_for_review(),
                    CoordinationError::Conflict(format!(
                        "batch member {assignment} must be a ready handoff"
                    ))
                );
                let Some(HandoffEvidence::Code {
                    commit,
                    completion_operation,
                }) = &a.handoff
                else {
                    return Err(CoordinationError::Conflict(format!(
                        "batch member {assignment} is not a code handoff"
                    )));
                };
                ensure_coordination!(
                    !paths.is_empty(),
                    CoordinationError::Conflict(format!("batch member {assignment} changes no paths"))
                );
                if let Some(other) = tickets
                    .iter()
                    .find(|t: &&BatchTicket| paths_overlap(&t.paths, paths))
                {
                    return Err(CoordinationError::Conflict(format!(
                        "batch members {} and {assignment} change overlapping paths; integrate one in a later batch",
                        other.assignment
                    )));
                }
                tickets.push(BatchTicket {
                    assignment: assignment.clone(),
                    ticket: a.ticket.clone(),
                    slug: a.slug.clone(),
                    source_commit: commit.clone(),
                    paths: paths.clone(),
                    shipping_commits: Vec::new(),
                    // HS2-H1CBM8: the operation the worker admitted at handoff. The ledger
                    // holding it is written as version three.
                    completion_operation: completion_operation.clone(),
                });
            }
            for member in &requested {
                Self::move_member(state, integrator, member, Phase::Handoff, Phase::Integrating)?;
            }
            let manifest = BatchManifest {
                id: batch_id.to_owned(),
                integrator: integrator.to_owned(),
                generation: generation.to_owned(),
                state: BatchState::Integrating,
                opened_at: now,
                tickets,
                main_commit: None,
                smoke_checks: Vec::new(),
                pushed_at: None,
                run: None,
                concluded_at: None,
                abort_reason: None,
                attributed: false,
                failures: Vec::new(),
                staging: staged_batch,
            };
            if manifest.staging.is_some() {
                ledger.version = ledger.version.max(LEDGER_VERSION_STAGED);
            }
            ledger.batches.insert(batch_id.to_owned(), manifest.clone());
            Ok(Ok(manifest))
        })?;
        outcome.map_err(|reason| {
            CoordinationError::Conflict(format!(
                "the batch circuit breaker is tripped ({reason}); integrate serially until main is green, then run batch-recover"
            ))
        })
    }

    /// The smoke gate or integration failed before push: nothing reached the remote, and
    /// every member returns to handoff for a later batch.
    pub fn batch_abort(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        batch_id: &str,
        reason: &str,
    ) -> Result<BatchManifest, CoordinationError> {
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().count() > MAX_REASON_CHARS {
            return Err(CoordinationError::Conflict(format!(
                "an abort reason of 1-{MAX_REASON_CHARS} characters is required"
            )));
        }
        self.change_batches(|state, ledger| {
            Self::integrator(state, integrator, generation, now)?;
            let batch = ledger
                .batches
                .get_mut(batch_id)
                .ok_or_else(|| CoordinationError::Conflict(format!("unknown batch {batch_id}")))?;
            match batch.state {
                BatchState::Aborted => {
                    ensure_coordination!(
                        batch.abort_reason.as_deref() == Some(reason),
                        CoordinationError::Conflict(format!(
                            "batch {batch_id} was already aborted for another reason"
                        ))
                    );
                }
                BatchState::Integrating => {
                    batch.state = BatchState::Aborted;
                    batch.abort_reason = Some(reason.to_owned());
                    batch.concluded_at = Some(now);
                }
                state => {
                    return Err(CoordinationError::Conflict(format!(
                        "batch {batch_id} is {state}; only an unpushed batch can be aborted"
                    )));
                }
            }
            let members: Vec<String> = batch.tickets.iter().map(|t| t.assignment.clone()).collect();
            let batch = batch.clone();
            for member in members {
                Self::move_member(
                    state,
                    integrator,
                    &member,
                    Phase::Integrating,
                    Phase::Handoff,
                )?;
            }
            Ok(batch)
        })
    }

    /// Record the one push: the exact pushed main commit, each member's shipping commits
    /// and the smoke checks that passed. Every member enters CI.
    #[allow(clippy::too_many_arguments)] // HS2-9G0M3V: one durable transition with explicit evidence.
    pub fn batch_pushed(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        batch_id: &str,
        main_commit: &str,
        shipping: BTreeMap<String, Vec<String>>,
        smoke_checks: Vec<String>,
    ) -> Result<BatchManifest, CoordinationError> {
        if !valid_full_sha(main_commit) {
            return Err(CoordinationError::Conflict(
                "the batch main commit must be a full SHA".into(),
            ));
        }
        if smoke_checks.is_empty() || smoke_checks.iter().any(|c| c.trim().is_empty()) {
            return Err(CoordinationError::Conflict(
                "record the smoke checks that passed".into(),
            ));
        }
        if shipping
            .values()
            .any(|shas| shas.is_empty() || shas.iter().any(|sha| !valid_full_sha(sha)))
        {
            return Err(CoordinationError::Conflict(
                "each member needs full shipping commit SHAs".into(),
            ));
        }
        self.change_batches(|state, ledger| {
            Self::batch_integrator(state, integrator, generation, now)?;
            let batch = ledger
                .batches
                .get_mut(batch_id)
                .ok_or_else(|| CoordinationError::Conflict(format!("unknown batch {batch_id}")))?;
            ensure_coordination!(
                batch.staging.is_none(),
                CoordinationError::Conflict(format!(
                    "batch {batch_id} is staged; record its integration-branch push with batch-staged"
                ))
            );
            let members: BTreeSet<&str> = batch
                .tickets
                .iter()
                .map(|t| t.assignment.as_str())
                .collect();
            ensure_coordination!(
                shipping.keys().map(String::as_str).collect::<BTreeSet<_>>() == members,
                CoordinationError::Conflict("record shipping commits for exactly the batch members".into())
            );
            match batch.state {
                BatchState::Ci => {
                    ensure_coordination!(
                        batch.main_commit.as_deref() == Some(main_commit)
                            && batch.smoke_checks == smoke_checks
                            && batch
                                .tickets
                                .iter()
                                .all(|t| shipping.get(&t.assignment) == Some(&t.shipping_commits)),
                        CoordinationError::Conflict(format!(
                            "batch {batch_id} already recorded a different push"
                        ))
                    );
                }
                BatchState::Integrating => {
                    for ticket in &mut batch.tickets {
                        ticket.shipping_commits = shipping[&ticket.assignment].clone();
                    }
                    batch.main_commit = Some(main_commit.to_owned());
                    batch.smoke_checks = smoke_checks;
                    batch.pushed_at = Some(now);
                    batch.state = BatchState::Ci;
                }
                state => {
                    return Err(CoordinationError::Conflict(format!(
                        "batch {batch_id} is {state}; only an integrating batch is pushed"
                    )));
                }
            }
            let batch = batch.clone();
            for member in batch.assignments() {
                Self::move_member(state, integrator, member, Phase::Integrating, Phase::Ci)?;
            }
            Ok(batch)
        })
    }

    /// Record the covering CI run. Green completes nothing by itself but lets the tickets
    /// complete and clears the breaker; red counts toward the breaker. A rerun that turns a
    /// red batch green is accepted; a green batch never turns red.
    #[allow(clippy::too_many_arguments)] // HS2-9G0M3V: one durable transition with explicit evidence.
    pub fn batch_result(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        batch_id: &str,
        run: &str,
        conclusion: BatchConclusion,
        limits: CircuitBreaker,
    ) -> Result<BatchResultReport, CoordinationError> {
        valid_id("CI run id", run)?;
        self.change_batches(|state, ledger| {
            Self::integrator(state, integrator, generation, now)?;
            if ledger
                .batches
                .get(batch_id)
                .is_some_and(|b| b.staging.is_some())
            {
                return Self::staged_result(
                    state, ledger, integrator, now, batch_id, run, conclusion, limits,
                );
            }
            let batch = ledger
                .batches
                .get_mut(batch_id)
                .ok_or_else(|| CoordinationError::Conflict(format!("unknown batch {batch_id}")))?;
            let main_commit = batch.main_commit.clone().unwrap_or_default();
            let target = match conclusion {
                BatchConclusion::Success => BatchState::Green,
                BatchConclusion::Failure => BatchState::Red,
            };
            let mut notify = None;
            if batch.state == target && batch.run.as_deref() == Some(run) {
                // Replay of the same result.
            } else {
                match (batch.state, target) {
                    (BatchState::Ci, _) | (BatchState::Red, BatchState::Green) => {}
                    (state, _) => {
                        return Err(CoordinationError::Conflict(format!(
                            "batch {batch_id} is {state}; record a CI result only for a pushed batch"
                        )));
                    }
                }
                batch.state = target;
                batch.run = Some(run.to_owned());
                batch.concluded_at = Some(now);
                match target {
                    BatchState::Green => ledger.breaker.record_green(now, run, &main_commit),
                    _ => {
                        notify = ledger
                            .record_red(now, Some(&main_commit), limits)
                            .map(|reason| {
                                format!(
                                    "Batch integration fell back to serial: {reason}. Integrate serially until main is green, then run batch-recover."
                                )
                            });
                    }
                }
            }
            Ok(BatchResultReport {
                batch: ledger.batches[batch_id].clone(),
                breaker: ledger.breaker_report(),
                notify,
            })
        })
    }

    /// Record the follow-up bug for every failure a red batch caused. The set replaces
    /// nothing: a known key must keep its follow-up.
    pub fn batch_follow_ups(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        batch_id: &str,
        failures: Vec<BatchFailure>,
    ) -> Result<BatchManifest, CoordinationError> {
        if failures.is_empty() {
            return Err(CoordinationError::Conflict(
                "record at least one failure follow-up".into(),
            ));
        }
        for failure in &failures {
            valid_id("failure key", &failure.key)?;
            if failure.follow_up.trim().is_empty() {
                return Err(CoordinationError::Conflict(format!(
                    "failure {} needs a follow-up ticket",
                    failure.key
                )));
            }
        }
        self.change_batches(|state, ledger| {
            Self::integrator(state, integrator, generation, now)?;
            let batch = ledger
                .batches
                .get_mut(batch_id)
                .ok_or_else(|| CoordinationError::Conflict(format!("unknown batch {batch_id}")))?;
            ensure_coordination!(
                batch.state == BatchState::Red,
                CoordinationError::Conflict(format!(
                    "batch {batch_id} is {}; follow-ups record a red batch's failures",
                    batch.state
                ))
            );
            for failure in failures {
                if let Some(known) = batch.failures.iter_mut().find(|f| f.key == failure.key) {
                    ensure_coordination!(
                        known.follow_up == failure.follow_up,
                        CoordinationError::Conflict(format!(
                            "failure {} already has follow-up {}",
                            failure.key, known.follow_up
                        ))
                    );
                    for suspect in failure.suspects {
                        if !known.suspects.contains(&suspect) {
                            known.suspects.push(suspect);
                        }
                    }
                    if known.follow_up_ticket.is_none() {
                        known.follow_up_ticket = failure.follow_up_ticket;
                    }
                } else {
                    batch.failures.push(failure);
                }
            }
            batch.attributed = true;
            Ok(batch.clone())
        })
    }

    /// Clear a tripped breaker after a green covering run on `main`. The CLI verifies the
    /// run's commit contains the newest red batch's push.
    pub fn batch_recover(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        run: &str,
        main_commit: &str,
    ) -> std::result::Result<BreakerState, CoordinationError> {
        valid_id("CI run id", run)?;
        if !valid_full_sha(main_commit) {
            return Err(CoordinationError::Invalid(
                "recovery requires the green run's full main SHA".into(),
            ));
        }
        self.change_batch_transaction(
            |state, ledger| {
                Self::integrator(state, integrator, generation, now)?;
                if ledger.breaker.tripped.is_none() {
                    if !ledger
                        .breaker
                        .recovered
                        .as_ref()
                        .is_some_and(|r| r.run == run && r.main_commit == main_commit)
                    {
                        return Err(CoordinationError::Conflict(
                            "the batch circuit breaker is not tripped".into(),
                        ));
                    }
                    return Ok(ledger.breaker.clone());
                }
                ledger.breaker.record_green(now, run, main_commit);
                Ok(ledger.breaker.clone())
            },
            CoordinationError::from,
        )
    }

    /// Refuse an individual mailbox move that would bypass the batch it belongs to.
    pub(super) fn batch_mark_rule(
        ledger: &BatchLedger,
        id: &str,
        from: Phase,
        to: Phase,
    ) -> Result<(), CoordinationError> {
        let Some(batch) = ledger.batch_of(id) else {
            return Ok(());
        };
        if from == to {
            return Ok(());
        }
        match to {
            Phase::Done => batch.completable(),
            Phase::Integrating | Phase::Ci | Phase::Handoff | Phase::SuspendedIntegration => {
                Err(CoordinationError::Conflict(format!(
                    "assignment {id} belongs to batch {}; batch members move with batch-open, batch-abort and batch-pushed",
                    batch.id
                )))
            }
            _ => Ok(()),
        }
    }
}
