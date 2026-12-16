//! HS2-EBHDSB: durable records of work dispatched to exact target tickets.
//!
//! A run is this machine's account of one dispatch attempt. It never holds a lock of
//! its own: the target ticket's claim is the only lock, and a run records what the
//! target answered. History keeps every transition, including repeated ones.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::contract::{valid_identifier, valid_token};
use super::reconcile::RunReconciliation;
use super::storage::{Storage, decode};
use super::*;

pub const MAX_RUNS: usize = 1024;
pub const MAX_RUN_HISTORY: usize = 64;
const MAX_RUN_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Recorded before the target was asked; nothing is known to be held there.
    Requested,
    /// Handed to the target's own dispatcher (marked Up Next); no claim yet.
    Queued,
    /// The target ticket is claimed for this run's worker.
    Dispatched,
    Completed,
    Failed,
    Cancelled,
    /// A person or another worker took the target ticket over.
    Intervened,
}

impl RunState {
    pub const ALL: [Self; 7] = [
        Self::Requested,
        Self::Queued,
        Self::Dispatched,
        Self::Completed,
        Self::Failed,
        Self::Cancelled,
        Self::Intervened,
    ];

    /// A run whose worker still works its target ticket (or is about to).
    pub fn is_active(self) -> bool {
        matches!(self, Self::Requested | Self::Queued | Self::Dispatched)
    }

    /// HS2-0P90V8: a run that still owns its target ticket: every unfinished run,
    /// including an `intervened` one whose worker let the ticket go (in review,
    /// returned for corrections, or taken over). No second run may start on that
    /// ticket until a person corrects or cancels the run or the ticket finishes it.
    pub fn holds_target(self) -> bool {
        !self.is_terminal()
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    pub(super) fn placement_acknowledgement(
        self,
        reason: Option<&str>,
    ) -> Option<(DispatchMode, PlacementEvidence)> {
        use DispatchMode::{Direct, Dispatcher};
        use PlacementEvidence::{DispatchReply, RecoveredClaim};

        match (self, reason) {
            (Self::Dispatched, Some("claimed")) => Some((Direct, DispatchReply)),
            (Self::Queued, Some("queued_for_dispatcher")) => Some((Dispatcher, DispatchReply)),
            (Self::Dispatched, Some("claim_confirmed")) => Some((Direct, RecoveredClaim)),
            (Self::Dispatched, Some("assigned_by_dispatcher")) => {
                Some((Dispatcher, RecoveredClaim))
            }
            _ => None,
        }
    }

    /// The only edges a run may take. `Dispatched -> Dispatched` (a renewed lease) is
    /// an update, not a transition.
    pub fn may_become(self, next: Self) -> bool {
        use RunState::{Cancelled, Completed, Dispatched, Failed, Intervened, Queued, Requested};
        matches!(
            (self, next),
            // HS2-WBREDM: a ticket someone finished before the dispatch was recorded
            // completes the run; there is nothing left to dispatch.
            (Requested, Queued | Dispatched | Completed | Failed | Cancelled)
                | (
                    Queued,
                    Dispatched | Completed | Failed | Cancelled | Intervened
                )
                | (Dispatched, Completed | Failed | Cancelled | Intervened)
                // A run a person took over can be handed back, finish, or be dropped;
                // its ticket can also disappear from the target (HS2-WBREDM).
                | (Intervened, Dispatched | Completed | Failed | Cancelled)
        )
    }

    /// HS2-WBREDM: a person's correction may move an unfinished run to any other
    /// state, including backwards. A finished run stays finished: reopening it could
    /// put two active runs on one target ticket.
    pub fn may_be_corrected_to(self, next: Self) -> bool {
        !self.is_terminal() && self != next
    }
}

/// HS2-WBREDM: a deliberate control action recorded in a run's history. Each one is
/// its own entry, however often it is repeated or reversed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunControl {
    Pause,
    Resume,
    Handoff,
    Correct,
}

impl RunControl {
    pub const ALL: [Self; 4] = [Self::Pause, Self::Resume, Self::Handoff, Self::Correct];

    pub fn code(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Handoff => "handoff",
            Self::Correct => "correct",
        }
    }
}

/// HS2-WBREDM: the orchestrator does not act on the target for a paused run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunPause {
    pub since_ms: u64,
    /// A stable code, never free text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchMode {
    /// An exact claim of the target ticket for a named worker.
    Direct,
    /// The target's own dispatcher assigns the ticket; the orchestrator only queues it.
    Dispatcher,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunTicket {
    pub connection_id: String,
    pub native_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunTarget {
    pub target_id: String,
    pub connection_id: String,
    pub native_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunTransition {
    pub at_ms: u64,
    /// Absent for the first entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<RunState>,
    pub to: RunState,
    /// A stable code, never free text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<String>,
    /// HS2-WBREDM: set when a control action made this entry. `from` then equals `to`
    /// unless the action also changed the state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<RunControl>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub run_id: String,
    pub owner_checkout_id: String,
    /// The caller's idempotency key for this dispatch.
    pub operation_id: String,
    /// The orchestration ticket the work is for.
    pub ticket: RunTicket,
    pub target: RunTarget,
    pub mode: DispatchMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    pub state: RunState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at_ms: Option<u64>,
    /// A cancel was asked for but the target could not be told yet.
    #[serde(default)]
    pub cancel_requested: bool,
    /// HS2-7QHWHJ: the target ticket as last confirmed by a successful read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<RunObservation>,
    /// Set while the target cannot be confirmed; `observed` is then stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreachable: Option<RunUnreachable>,
    /// HS2-WBREDM: set while the run is paused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<RunPause>,
    /// HS2-WBREDM: the outcome of the last reconciliation that found something new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconciliation: Option<RunReconciliation>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub history: Vec<RunTransition>,
}

pub(super) enum PlacementEvidence {
    DispatchReply,
    RecoveredClaim,
}

impl Run {
    /// The first target acknowledgement remains evidence after a run ends.
    pub(super) fn confirmed_admission(&self) -> Option<&RunTransition> {
        self.history.iter().find(|entry| {
            entry.from == Some(RunState::Requested)
                && entry.control.is_none()
                && entry
                    .to
                    .placement_acknowledgement(entry.reason.as_deref())
                    .is_some_and(|(mode, _)| mode == self.mode)
        })
    }
}

/// The target ticket's state as of one successful read. Codes and identifiers only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunObservation {
    pub at_ms: u64,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at_ms: Option<u64>,
    /// HS2-ZNET66: how many claims the ticket has seen, so a claim taken and let go
    /// between two reads is still noticed. Absent from older records and providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_count: Option<u32>,
}

impl RunObservation {
    /// HS2-Z7A303: this read has seen fewer claims than `newer` did. Claim counts never
    /// fall, so it is an older replica's state, whenever it was read.
    pub fn claim_count_behind(&self, newer: &Self) -> bool {
        self.claim_count
            .zip(newer.claim_count)
            .is_some_and(|(this, newer)| this < newer)
    }

    /// The same facts, whenever they were read.
    pub fn same_facts(&self, other: &Self) -> bool {
        self.status == other.status
            && self.started_phase == other.started_phase
            && self.claimed_by == other.claimed_by
            && self.lease_expires_at_ms == other.lease_expires_at_ms
            && self.claim_count == other.claim_count
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunUnreachable {
    pub since_ms: u64,
    /// The stable code of why the target could not be confirmed.
    pub reason: String,
}

/// What a caller supplies to start a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRun {
    pub operation_id: String,
    pub ticket: RunTicket,
    pub target: RunTarget,
    pub mode: DispatchMode,
    pub worker_id: Option<String>,
}

/// HS2-9EJ4VX: what a reconciliation outcome was assessed on: the run's state and its
/// newest history entry. A run with either changed has moved on since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReconciliationBasis {
    pub state: RunState,
    pub last: Option<RunTransition>,
}

impl RunReconciliationBasis {
    pub fn of(run: &Run) -> Self {
        Self {
            state: run.state,
            last: run.history.last().cloned(),
        }
    }

    fn holds_for(&self, run: &Run) -> bool {
        self.state == run.state && self.last.as_ref() == run.history.last()
    }
}

/// A change to an existing run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunUpdate {
    pub to: Option<RunState>,
    pub reason: Option<String>,
    pub actor_id: Option<String>,
    /// `Some(None)` clears a lapsed or released lease.
    pub lease_expires_at_ms: Option<Option<u64>>,
    pub worker_id: Option<String>,
    pub cancel_requested: Option<bool>,
    /// HS2-7QHWHJ: a newer confirmed observation. One older than the stored
    /// observation is ignored, so late or replayed reads never move it backwards.
    pub observed: Option<RunObservation>,
    /// `Some(None)` records that the target answered again.
    pub unreachable: Option<Option<RunUnreachable>>,
    /// HS2-WBREDM: the control action this update is. With [`RunControl::Correct`] a
    /// state change follows [`RunState::may_be_corrected_to`] instead of the edges.
    pub control: Option<RunControl>,
    /// `Some(None)` resumes. Pausing a paused run keeps when it was first paused.
    pub paused: Option<Option<RunPause>>,
    /// A reconciliation outcome. One with the same facts as the stored outcome is
    /// ignored, so re-checking an unchanged world writes nothing.
    pub reconciliation: Option<RunReconciliation>,
    /// HS2-9EJ4VX: the run as the outcome above was assessed on. Checked under the run
    /// lock: if the run moved on since (another state, or a newer history entry such as
    /// a handoff), the outcome is stale and is dropped, as a transition would drop it
    /// (HS2-68DWAM). `None` stores the outcome unchecked.
    pub reconciliation_basis: Option<RunReconciliationBasis>,
    /// The change was learned from the target rather than done by the orchestrator.
    /// The registry ignores it; the event stream records it as the source.
    pub from_target: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunError {
    /// Another active run already stands for this target ticket.
    TargetActive,
    /// The worker already holds an active direct run on this target.
    WorkerBusy,
    /// The run is finished; it cannot be renewed, cancelled or changed.
    NotActive,
    InvalidTransition,
    NotFound,
    /// HS2-WBREDM: the run is paused; resume it before acting on its target.
    Paused,
}

impl RunError {
    pub fn code(self) -> &'static str {
        match self {
            Self::TargetActive => "run_target_active",
            Self::WorkerBusy => "run_worker_busy",
            Self::NotActive => "run_not_active",
            Self::InvalidTransition => "run_invalid_transition",
            Self::NotFound => "run_not_found",
            Self::Paused => "run_paused",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunFile {
    schema_version: u32,
    runs: Vec<Run>,
}

#[derive(Clone)]
pub struct RunRegistry {
    storage: Storage,
}

/// HS2-EZV83C: how many lock files the run operation locks are spread over. A run
/// always maps to the same one; two runs sharing one only wait for each other.
pub const RUN_OPERATION_STRIPES: u64 = 64;

thread_local! {
    /// The operation lock files this thread holds, so a nested operation on the same
    /// run (or a run on the same stripe) does not wait for itself.
    static HELD_OPERATION_LOCKS: std::cell::RefCell<Vec<std::path::PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// HS2-EZV83C: held while one operation reads a run, acts on its target and records
/// the outcome. Dropping it lets the next operation on that run proceed.
#[must_use = "the run is only protected while the guard is held"]
pub struct RunOperationGuard {
    held: Option<(std::path::PathBuf, crate::FileLock)>,
}

impl RunOperationGuard {
    /// True when this guard took the lock, false when this thread already held it.
    pub fn is_outermost(&self) -> bool {
        self.held.is_some()
    }
}

impl Drop for RunOperationGuard {
    fn drop(&mut self) {
        if let Some((path, lock)) = self.held.take() {
            HELD_OPERATION_LOCKS.with(|held| held.borrow_mut().retain(|item| *item != path));
            drop(lock);
        }
    }
}

/// FNV-1a: stable across processes and releases, unlike the standard hasher.
pub(crate) fn operation_stripe(owner_checkout_id: &str, run_id: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in owner_checkout_id
        .bytes()
        .chain(std::iter::once(0))
        .chain(run_id.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash % RUN_OPERATION_STRIPES
}

impl RunRegistry {
    pub fn new(home: &Path) -> Self {
        Self {
            storage: Storage::machine_named(home, "orchestration-runs.json"),
        }
    }

    /// HS2-EZV83C: serialize the operations on one run across threads and processes.
    /// An operation that changes the target (a claim taken, released or handed over)
    /// and then records the result holds this throughout, and so does a sync that
    /// reads the run and the target and records what it found. Without it, a sync
    /// that read the target half-way through the orchestrator's own handoff or cancel
    /// recorded that change as a person's intervention. Reentrant on one thread.
    pub fn operation_lock(
        &self,
        owner_checkout_id: &str,
        run_id: &str,
    ) -> Result<RunOperationGuard, OrchestrationError> {
        valid_token(run_id)?;
        self.lock_stripe(owner_checkout_id, "orchestration-run-operations", run_id)
    }

    /// Keep confirmed recovery admission and creating a run together for one ticket,
    /// including when callers dispatch it through different sites.
    pub fn admission_lock(
        &self,
        owner_checkout_id: &str,
        key: &TicketKey,
    ) -> Result<RunOperationGuard, OrchestrationError> {
        let key = serde_json::to_string(key).map_err(|_| OrchestrationError::Corrupt)?;
        self.lock_stripe(owner_checkout_id, "orchestration-run-admission", &key)
    }

    fn lock_stripe(
        &self,
        owner_checkout_id: &str,
        directory: &str,
        key: &str,
    ) -> Result<RunOperationGuard, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let stripe = operation_stripe(owner_checkout_id, key);
        let storage = Storage::machine_named(
            self.storage.anchor(),
            &format!("{directory}/{stripe:02}.json"),
        );
        let path = storage.path.clone();
        if HELD_OPERATION_LOCKS.with(|held| held.borrow().contains(&path)) {
            return Ok(RunOperationGuard { held: None });
        }
        let lock = storage.lock()?;
        HELD_OPERATION_LOCKS.with(|held| held.borrow_mut().push(path.clone()));
        Ok(RunOperationGuard {
            held: Some((path, lock)),
        })
    }

    fn read_file(&self) -> Result<RunFile, OrchestrationError> {
        let Some(bytes) = self.storage.read(MAX_RUN_BYTES)? else {
            return Ok(RunFile {
                schema_version: ORCHESTRATION_VERSION,
                runs: Vec::new(),
            });
        };
        let file: RunFile = decode(&bytes)?;
        for run in &file.runs {
            validate(run).map_err(|_| OrchestrationError::Corrupt)?;
        }
        Ok(file)
    }

    fn write_file(&self, file: &RunFile) -> Result<(), OrchestrationError> {
        let bytes = serde_json::to_vec(file).map_err(|_| OrchestrationError::Corrupt)?;
        self.storage.write(&bytes, MAX_RUN_BYTES)
    }

    pub fn get(&self, owner_checkout_id: &str, run_id: &str) -> Result<Run, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        valid_token(run_id)?;
        self.read_file()?
            .runs
            .into_iter()
            .find(|run| run.run_id == run_id && run.owner_checkout_id == owner_checkout_id)
            .ok_or(OrchestrationError::Run(RunError::NotFound))
    }

    /// Runs of one owning checkout, oldest first.
    pub fn list(
        &self,
        owner_checkout_id: &str,
        active_only: bool,
    ) -> Result<Vec<Run>, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        Ok(self
            .read_file()?
            .runs
            .into_iter()
            .filter(|run| run.owner_checkout_id == owner_checkout_id)
            // `--active` leaves out finished runs only (HS2-0P90V8).
            .filter(|run| !active_only || run.state.holds_target())
            .collect())
    }

    /// HS2-WBREDM: every owning checkout that has an unfinished run, so a restarted
    /// host knows which runs to reconcile without being asked about each owner.
    pub fn unfinished_owners(&self) -> Result<Vec<String>, OrchestrationError> {
        let owners: std::collections::BTreeSet<String> = self
            .read_file()?
            .runs
            .into_iter()
            .filter(|run| !run.state.is_terminal())
            .map(|run| run.owner_checkout_id)
            .collect();
        Ok(owners.into_iter().collect())
    }

    /// Start a run in `requested`, or return the run an earlier request with the same
    /// operation id started (`false`). The same operation id for a different target,
    /// ticket, mode or worker conflicts. A target ticket has at most one active run.
    pub fn begin(
        &self,
        owner_checkout_id: &str,
        new: NewRun,
        actor_id: Option<String>,
        tx: &mut Transaction<'_>,
    ) -> Result<(Run, bool), OrchestrationError> {
        self.begin_in(
            owner_checkout_id,
            new,
            &ProjectSites::default(),
            actor_id,
            tx,
        )
    }

    /// HS2-SHH7WW: [`Self::begin`] where several targets are sites of one project. A
    /// ticket of the project has at most one active run whichever site it was
    /// dispatched through, and a worker one active direct run per project.
    pub fn begin_in(
        &self,
        owner_checkout_id: &str,
        new: NewRun,
        sites: &ProjectSites,
        actor_id: Option<String>,
        tx: &mut Transaction<'_>,
    ) -> Result<(Run, bool), OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        let now_ms = tx.clock.now_ms();
        let mut run = Run {
            run_id: String::new(),
            owner_checkout_id: owner_checkout_id.into(),
            operation_id: new.operation_id,
            ticket: new.ticket,
            target: new.target,
            mode: new.mode,
            worker_id: new.worker_id,
            state: RunState::Requested,
            lease_expires_at_ms: None,
            cancel_requested: false,
            observed: None,
            unreachable: None,
            paused: None,
            reconciliation: None,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            history: vec![RunTransition {
                at_ms: now_ms,
                from: None,
                to: RunState::Requested,
                reason: None,
                actor_id,
                control: None,
            }],
        };
        match (run.mode, &run.worker_id) {
            (DispatchMode::Direct, None) => {
                return Err(OrchestrationError::Invalid(
                    "a direct dispatch names its worker",
                ));
            }
            (DispatchMode::Dispatcher, Some(_)) => {
                return Err(OrchestrationError::Invalid(
                    "the target's dispatcher chooses the worker",
                ));
            }
            _ => {}
        }
        validate_fields(&run)?;
        let _lock = self.storage.lock()?;
        let mut file = self.read_file()?;
        let owned = |other: &&Run| other.owner_checkout_id == owner_checkout_id;
        if let Some(existing) = file
            .runs
            .iter()
            .filter(owned)
            .find(|other| other.operation_id == run.operation_id)
        {
            let same = existing.ticket == run.ticket
                && existing.target == run.target
                && existing.mode == run.mode
                // A dispatcher run learns its worker later; that is not a difference.
                && (run.mode == DispatchMode::Dispatcher || existing.worker_id == run.worker_id);
            return if same {
                Ok((existing.clone(), false))
            } else {
                Err(OrchestrationError::Conflict)
            };
        }
        // HS2-0P90V8: an intervened run still owns its ticket, so it refuses a second
        // run there; its worker let go, so it no longer keeps that worker busy.
        if file
            .runs
            .iter()
            .filter(owned)
            .filter(|r| r.state.holds_target())
            .any(|other| sites.same_ticket(&other.target, &run.target))
        {
            return Err(OrchestrationError::Run(RunError::TargetActive));
        }
        let active = || {
            file.runs
                .iter()
                .filter(owned)
                .filter(|r| r.state.is_active())
        };
        if run.mode == DispatchMode::Direct
            && active().any(|other| {
                other.mode == DispatchMode::Direct
                    && other.worker_id == run.worker_id
                    && sites.same_project(&other.target.target_id, &run.target.target_id)
            })
        {
            return Err(OrchestrationError::Run(RunError::WorkerBusy));
        }
        run.run_id = tx.token();
        validate(&run)?;
        prune(&mut file);
        if file.runs.len() >= MAX_RUNS {
            return Err(OrchestrationError::Capacity);
        }
        file.runs.push(run.clone());
        self.write_file(&file)?;
        Ok((run, true))
    }

    /// Apply one change. A state change must follow [`RunState::may_become`]; anything
    /// else on a finished run is refused. An update that changes nothing writes nothing.
    pub fn update(
        &self,
        owner_checkout_id: &str,
        run_id: &str,
        update: RunUpdate,
        tx: &mut Transaction<'_>,
    ) -> Result<Run, OrchestrationError> {
        valid_identifier(owner_checkout_id)?;
        valid_token(run_id)?;
        let now_ms = tx.clock.now_ms();
        let _lock = self.storage.lock()?;
        let mut file = self.read_file()?;
        let run = file
            .runs
            .iter_mut()
            .find(|run| run.run_id == run_id && run.owner_checkout_id == owner_checkout_id)
            .ok_or(OrchestrationError::Run(RunError::NotFound))?;
        let before = run.clone();
        if run.state.is_terminal() {
            return Err(OrchestrationError::Run(RunError::NotActive));
        }
        let mut entry = None;
        if let Some(to) = update.to.filter(|to| *to != run.state) {
            let allowed = if update.control == Some(RunControl::Correct) {
                run.state.may_be_corrected_to(to)
            } else {
                run.state.may_become(to)
            };
            if !allowed {
                return Err(OrchestrationError::Run(RunError::InvalidTransition));
            }
            entry = Some(RunTransition {
                at_ms: now_ms,
                from: Some(run.state),
                to,
                reason: update.reason.clone(),
                actor_id: update.actor_id.clone(),
                control: update.control,
            });
            run.state = to;
            if !matches!(to, RunState::Dispatched) {
                run.lease_expires_at_ms = None;
            }
            // HS2-68DWAM: the stored outcome was assessed on the earlier state, so a
            // transition supersedes it; a finished run depends on nothing any more.
            // An outcome this update carries is stored below, for the new state.
            run.reconciliation = None;
            if to.is_terminal() {
                run.cancel_requested = false;
                run.paused = None;
            }
        }
        if let Some(lease) = update.lease_expires_at_ms {
            run.lease_expires_at_ms = lease;
        }
        if let Some(worker) = update.worker_id {
            run.worker_id = Some(worker);
        }
        if let Some(cancel) = update.cancel_requested {
            run.cancel_requested = cancel && !run.state.is_terminal();
        }
        // HS2-Z7A303: a ticket's claim count never falls, so a read with a lower one
        // is from a replica that has not caught up; it never replaces a newer record.
        if let Some(observed) = update.observed
            && run.observed.as_ref().is_none_or(|current| {
                observed.at_ms >= current.at_ms && !observed.claim_count_behind(current)
            })
        {
            run.observed = Some(observed);
        }
        if let Some(unreachable) = update.unreachable {
            // Keep when the outage began; a repeated failure does not restart it.
            run.unreachable = match (unreachable, run.unreachable.take()) {
                (Some(_), Some(since)) => Some(since),
                (next, _) => next,
            };
        }
        if let Some(paused) = update.paused.filter(|_| !run.state.is_terminal()) {
            // Keep when the pause began; pausing again does not restart it.
            run.paused = match (paused, run.paused.take()) {
                (Some(_), Some(since)) => Some(since),
                (next, _) => next,
            };
        }
        if let Some(found) = update.reconciliation
            && update
                .reconciliation_basis
                .as_ref()
                .is_none_or(|basis| basis.holds_for(&before))
            && run
                .reconciliation
                .as_ref()
                .is_none_or(|current| !current.same_facts(&found))
        {
            run.reconciliation = Some(found);
        }
        // HS2-WBREDM: a control action that changed the worker or the pause without
        // changing the state is still its own history entry.
        if entry.is_none()
            && update.control.is_some()
            && (run.worker_id != before.worker_id
                || run.paused.is_some() != before.paused.is_some())
        {
            entry = Some(RunTransition {
                at_ms: now_ms,
                from: Some(run.state),
                to: run.state,
                reason: update.reason,
                actor_id: update.actor_id,
                control: update.control,
            });
        }
        if let Some(entry) = entry {
            run.history.push(entry);
            // Preserve the request and its first acknowledged placement through retention.
            if run.history.len() > MAX_RUN_HISTORY {
                let first_admitted = run.confirmed_admission();
                let drop_index = if first_admitted == run.history.get(1) {
                    2
                } else {
                    1
                };
                run.history.remove(drop_index);
            }
        }
        if *run == before {
            return Ok(before);
        }
        run.updated_at_ms = now_ms;
        validate(run)?;
        let updated = run.clone();
        self.write_file(&file)?;
        Ok(updated)
    }
}

/// At capacity, forget the oldest finished run; an active or taken-over run stays.
fn prune(file: &mut RunFile) {
    while file.runs.len() >= MAX_RUNS {
        let Some(index) = file.runs.iter().position(|run| run.state.is_terminal()) else {
            return;
        };
        file.runs.remove(index);
    }
}

fn native(value: &str) -> Result<(), OrchestrationError> {
    if value.is_empty()
        || value.len() > 200
        || value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '\\'))
    {
        return Err(OrchestrationError::Invalid(
            "bounded native ticket id required",
        ));
    }
    Ok(())
}

fn validate(run: &Run) -> Result<(), OrchestrationError> {
    valid_token(&run.run_id)?;
    validate_fields(run)
}

/// Everything but the run id, so a request is checked before an id is minted.
fn validate_fields(run: &Run) -> Result<(), OrchestrationError> {
    valid_identifier(&run.owner_checkout_id)?;
    valid_identifier(&run.operation_id)?;
    valid_identifier(&run.ticket.connection_id)?;
    native(&run.ticket.native_id)?;
    valid_token(&run.target.target_id)?;
    valid_identifier(&run.target.connection_id)?;
    native(&run.target.native_id)?;
    if let Some(worker) = &run.worker_id {
        valid_identifier(worker)?;
    }
    if run.history.is_empty() || run.history.len() > MAX_RUN_HISTORY {
        return Err(OrchestrationError::Invalid("bounded run history required"));
    }
    for entry in &run.history {
        for value in [&entry.reason, &entry.actor_id].into_iter().flatten() {
            valid_identifier(value)?;
        }
    }
    if let Some(observed) = &run.observed {
        for value in [
            Some(&observed.status),
            observed.started_phase.as_ref(),
            observed.claimed_by.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            valid_identifier(value)?;
        }
    }
    if let Some(unreachable) = &run.unreachable {
        valid_identifier(&unreachable.reason)?;
    }
    if let Some(paused) = &run.paused {
        for value in [&paused.reason, &paused.actor_id].into_iter().flatten() {
            valid_identifier(value)?;
        }
    }
    if let Some(found) = &run.reconciliation {
        found.validate()?;
    }
    Ok(())
}
