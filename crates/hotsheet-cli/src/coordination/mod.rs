//! Durable, same-project local mailboxes and event waits (HS2-76VMYG).
//! Assignment is a reservation, not a ticket claim or permission to integrate.

mod assignment;
mod authority;
#[cfg(test)]
mod authority_tests;
pub mod batch;
pub mod batch_staged;
#[cfg(test)]
mod batch_staged_tests;
#[cfg(test)]
mod batch_tests;
pub mod contract;
pub mod development_strategy;
#[cfg(test)]
mod development_strategy_tests;
mod eligibility;
mod error;
#[cfg(test)]
mod findings_review_return_tests;
mod identity;
#[cfg(test)]
mod identity_tests;
mod next_plan;
#[cfg(test)]
mod next_plan_tests;
pub mod preferences;
#[cfg(test)]
mod preferences_tests;
mod retire;
#[cfg(test)]
mod retire_tests;
mod review_return;
#[cfg(test)]
mod review_return_tests;
pub mod scope;
#[cfg(test)]
mod scope_tests;
mod snapshot;
mod source_support;
#[cfg(test)]
mod source_support_tests;
pub mod speculation;
pub mod speculation_api;
pub mod speculation_runtime;
#[cfg(test)]
mod speculation_tests;
pub mod strategy;
#[cfg(test)]
mod strategy_tests;
#[cfg(test)]
mod tests;
mod wait;
pub mod worker_view;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail, ensure};
use hotsheet_ticketing::{FileLock, FsStore, TicketRef, checkouts, git_connection_id, ops};
use sha2::{Digest, Sha256};

pub use assignment::DirectAssignment;
pub use authority::{CAPABILITIES, Capabilities};
pub use contract::{
    Assignment, AssignmentTransition, Authority, CoverageGap, CoverageGapReason, HandoffEvidence,
    IntegrationReport, IntegrationSuspension, NextPlanEntry, Phase, PlanEvent, PlanEventKind,
    PlannedTicket, PrerequisiteGate, ReturnRoute, Role, Session, Snapshot, State, TransitionActor,
    TransitionKind, WaitRequest,
};
pub use development_strategy::{DevelopmentPolicy, DevelopmentPreset};
pub use error::CoordinationError;
pub use identity::{IdentityReport, IdentityStatus};
pub use preferences::{
    PreferenceRequest, RefusalReason, RequestRefusal, TicketFilter, WorkerMatch, WorkerPreferences,
};
pub use retire::{RetiredAssignment, RetirementReport, SkippedRetirement};
pub use strategy::{IntegrationStrategy, StrategyPolicy, StrategyRequest};

pub struct Coordinator {
    pub(crate) directory: PathBuf,
    pub(crate) project: PathBuf,
    pub(crate) source: PathBuf,
    pub(crate) registry_home: PathBuf,
    project_id: String,
    source_id: String,
    /// Deterministic interleaving point: runs once after a waiting dispatcher observes
    /// dispatcher authority and before its atomic registration (HS2-TWZW7X).
    #[cfg(test)]
    pub(crate) before_dispatcher_register: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Runs after the atomic attempt, so a test can inspect a rejected registration
    /// before publishing another authority change (HS2-ZKWCE0).
    #[cfg(test)]
    pub(crate) after_dispatcher_register: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Readiness signal: runs once a dispatcher wait is subscribed and waiting unregistered,
    /// so tests never infer that state from elapsed time (HS2-TWZW7X).
    #[cfg(test)]
    pub(crate) waiting_unregistered: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// Fresh reservation checks run under the ticket transaction and state lock, after the
/// current assignment authority is verified: the state and any replayed operation.
pub type ReservationCheck<'a> = Box<dyn FnOnce(&State, Option<&Assignment>) -> Result<()> + 'a>;

/// HS2-26JAEN: what a reservation records beside the pool, run under the same lock as
/// the reservation itself (also for a replay), so no reader sees one without the other.
pub type ReservationRecord<'a> =
    Box<dyn FnOnce(&Coordinator, &State, &Assignment) -> Result<()> + 'a>;

fn valid_full_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl Coordinator {
    /// Idempotent local setup. The directory is under the shipping checkout's private
    /// git directory, so worker worktrees share it and no local path enters a commit.
    pub fn open(project: &Path, source: &Path) -> Result<Self> {
        Self::open_with_registry_home(project, source, hotsheet_plugins::hotsheet_home())
            .map_err(anyhow::Error::from)
    }

    /// Use the host's injected machine home for registered checkout lookups.
    /// A server must not consult a process-global checkout registry (HS2-DBECD0).
    pub fn open_with_registry_home(
        project: &Path,
        source: &Path,
        registry_home: PathBuf,
    ) -> Result<Self, CoordinationError> {
        let this = Self::locate(project, source, registry_home)?;
        this.change(|_| Ok(()))?;
        Ok(this)
    }

    /// Resolve the shipping checkout, pool directory and current ids without reading the pool.
    fn locate(project: &Path, source: &Path, registry_home: PathBuf) -> Result<Self> {
        let project = hotsheet_sync::paths::canonicalize(project)?;
        let output = hotsheet_ticketing::git::launch("git")
            .arg("-C")
            .arg(&project)
            .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .output()?;
        ensure!(
            output.status.success(),
            CoordinationError::Invalid("project must be a code Git checkout".into())
        );
        let common = PathBuf::from(String::from_utf8(output.stdout)?.trim());
        let shipping = common
            .parent()
            .ok_or_else(|| anyhow::anyhow!("missing shipping checkout"))?;
        let project_id = checkouts::checkout_id(shipping)?;
        let directory = common.join("hotsheet-coordination");
        fs::create_dir_all(&directory)?;
        let source = hotsheet_sync::paths::canonicalize(source)?;
        Ok(Self {
            directory,
            project: shipping.to_path_buf(),
            source_id: format!("{:x}", Sha256::digest(source.to_string_lossy().as_bytes())),
            source,
            registry_home,
            project_id,
            #[cfg(test)]
            before_dispatcher_register: std::sync::Mutex::new(None),
            #[cfg(test)]
            after_dispatcher_register: std::sync::Mutex::new(None),
            #[cfg(test)]
            waiting_unregistered: std::sync::Mutex::new(None),
        })
    }

    fn lock(&self) -> Result<FileLock> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join("state.lock"))?;
        Ok(FileLock::acquire(file)?)
    }

    fn write_state(&self, state: &State, path: &Path) -> Result<()> {
        let mut temporary = tempfile::NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer_pretty(&mut temporary, state)?;
        temporary.write_all(b"\n")?;
        temporary.as_file().sync_all()?;
        hotsheet_sync::files::persist(temporary, path)?;
        Ok(())
    }

    fn change<T>(&self, update: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let _lock = self.lock()?;
        let path = self.directory.join("state.json");
        let mut state = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<State>(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                State::new(self.project_id.clone(), self.source_id.clone())
            }
            Err(error) => return Err(error.into()),
        };
        // HS2-TWZW7X: schema four is read and written only once the live integrator has
        // explicitly enabled dispatcher authority; schema five only once it has published
        // reviewed shared documents (HS2-YHYNJ6); schema six only after the live
        // integrator suspends a gate-blocked integration (HS2-2D3099); schema eight only once
        // an integrator records a non-serial strategy (HS2-NEY1QH); schema nine only once a
        // worker states ticket preferences (HS2-6WFCZR). Newer is refused.
        ensure!(
            matches!(state.version, 1..=9),
            CoordinationError::UnsupportedVersion(format!(
                "incompatible coordination state: pool schema {} is not supported by this executable",
                state.version,
            )),
        );
        let before = state.clone();
        // HS2-67N8SJ: a pool whose ids predate a proven checkout or store move follows it
        // here, under the lock; any other id mismatch is refused naming the repair command.
        let migration = self.reconcile_identity(&mut state)?;
        if state.version == 1 {
            for assignment in state.assignments.values_mut() {
                if let Some(commit) = assignment.commit.as_ref() {
                    assignment.handoff = Some(HandoffEvidence::Code {
                        commit: commit.clone(),
                    });
                }
            }
        }
        // HS2-AEBJYN: schema-two mutators do not fence returned findings from Done.
        // Upgrade before exposing any state so those older mutators refuse this pool.
        // A schema-four pool is never lowered (HS2-TWZW7X).
        state.version = state.version.max(3);
        let result = update(&mut state)?;
        Self::schema_fence(&state)?;
        if state != before || !path.exists() {
            state.revision += 1;
            self.write_state(&state, &path)?;
        }
        if let Some(line) = migration {
            self.record_migration(&line)?;
        }
        Ok(result)
    }

    pub fn state(&self) -> Result<State> {
        self.change(|state| Ok(state.clone()))
    }

    pub fn register(
        &self,
        role: Role,
        id: &str,
        generation: &str,
        now: i64,
        lease: i64,
        return_route: ReturnRoute,
    ) -> Result<()> {
        self.register_with_strategy(
            role,
            id,
            generation,
            now,
            lease,
            return_route,
            StrategyRequest::default(),
        )
    }

    /// Register with an integrator strategy selection (HS2-NEY1QH). Any role other than
    /// the integrator must pass the default request.
    #[allow(clippy::too_many_arguments)] // HS2-NEY1QH: one atomic registration, every field explicit.
    pub fn register_with_strategy(
        &self,
        role: Role,
        id: &str,
        generation: &str,
        now: i64,
        lease: i64,
        return_route: ReturnRoute,
        strategy: StrategyRequest,
    ) -> Result<()> {
        self.register_full(
            role,
            id,
            generation,
            now,
            lease,
            return_route,
            strategy,
            PreferenceRequest::keep(),
        )
    }

    /// Register with an integrator strategy and a worker preference statement
    /// (HS2-NEY1QH, HS2-6WFCZR). Each role passes the defaults for the other's fields.
    #[allow(clippy::too_many_arguments)] // HS2-6WFCZR: one atomic registration, every field explicit.
    pub fn register_full(
        &self,
        role: Role,
        id: &str,
        generation: &str,
        now: i64,
        lease: i64,
        return_route: ReturnRoute,
        strategy: StrategyRequest,
        preferences: PreferenceRequest,
    ) -> Result<()> {
        Self::valid_registration(id, generation, lease)?;
        self.change(|state| {
            if role == Role::Dispatcher {
                Self::require_dispatcher_authority(state)?;
            }
            Self::register_in(
                state,
                role,
                id,
                generation,
                now,
                lease,
                return_route,
                strategy,
                preferences,
            )
        })
    }

    /// Atomically register unless this is a dispatcher without dispatcher authority, which
    /// returns `false` without changing state. Duplicate and stale-generation conflicts
    /// still fail (HS2-TWZW7X).
    pub fn try_register(
        &self,
        role: Role,
        id: &str,
        generation: &str,
        now: i64,
        lease: i64,
        return_route: ReturnRoute,
    ) -> Result<bool> {
        self.try_register_with_strategy(
            role,
            id,
            generation,
            now,
            lease,
            return_route,
            StrategyRequest::default(),
        )
    }

    #[allow(clippy::too_many_arguments)] // HS2-NEY1QH: one atomic registration, every field explicit.
    pub fn try_register_with_strategy(
        &self,
        role: Role,
        id: &str,
        generation: &str,
        now: i64,
        lease: i64,
        return_route: ReturnRoute,
        strategy: StrategyRequest,
    ) -> Result<bool> {
        self.try_register_full(
            role,
            id,
            generation,
            now,
            lease,
            return_route,
            strategy,
            PreferenceRequest::keep(),
        )
    }

    #[allow(clippy::too_many_arguments)] // HS2-6WFCZR: one atomic registration, every field explicit.
    pub fn try_register_full(
        &self,
        role: Role,
        id: &str,
        generation: &str,
        now: i64,
        lease: i64,
        return_route: ReturnRoute,
        strategy: StrategyRequest,
        preferences: PreferenceRequest,
    ) -> Result<bool> {
        Self::valid_registration(id, generation, lease)?;
        self.change(|state| {
            if role == Role::Dispatcher && Self::require_dispatcher_authority(state).is_err() {
                return Ok(false);
            }
            Self::register_in(
                state,
                role,
                id,
                generation,
                now,
                lease,
                return_route,
                strategy,
                preferences,
            )?;
            Ok(true)
        })
    }

    fn valid_registration(id: &str, generation: &str, lease: i64) -> Result<()> {
        ensure!(
            !id.trim().is_empty() && id.len() <= 256,
            "invalid session id"
        );
        ensure!(
            !generation.trim().is_empty() && generation.len() <= 256,
            "invalid session generation"
        );
        ensure!(
            (10..=3600).contains(&lease),
            "availability lease must be 10..3600 seconds"
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)] // HS2-NEY1QH: one atomic registration, every field explicit.
    fn register_in(
        state: &mut State,
        role: Role,
        id: &str,
        generation: &str,
        now: i64,
        lease: i64,
        return_route: ReturnRoute,
        strategy: StrategyRequest,
        preferences: PreferenceRequest,
    ) -> Result<()> {
        if role == Role::Worker
            && let Some(a) = state.active_assignment(id)
        {
            ensure!(
                a.generation == generation,
                "stale assignment requires explicit recovery; do not overwrite its worktree"
            );
        }
        let previous = match role {
            Role::Integrator => state.integrator.as_ref(),
            Role::Dispatcher => state.dispatcher.as_ref(),
            Role::Worker => state.workers.get(id),
        };
        if let Some(previous) = previous {
            ensure!(
                previous.id == id && previous.generation == generation || !previous.live(now),
                "another live session holds this role/worker identity"
            );
            if role == Role::Worker && previous.generation != generation {
                ensure!(
                    state.active_assignment(id).is_none(),
                    "stale assignment requires explicit recovery; do not overwrite its worktree"
                );
            }
        }
        let same = previous.filter(|p| p.id == id && p.generation == generation);
        let kept = same.map(|p| p.strategy);
        let kept_preferences = same.map(|p| p.preferences.clone());
        let strategy = Self::registered_strategy(state, role, kept, strategy)?;
        let preferences = Self::registered_preferences(state, role, kept_preferences, preferences)?;
        let session = Session {
            id: id.to_string(),
            generation: generation.to_string(),
            expires_at: now + lease,
            return_route,
            strategy,
            preferences,
        };
        match role {
            Role::Integrator => state.integrator = Some(session),
            Role::Dispatcher => state.dispatcher = Some(session),
            Role::Worker => {
                state.workers.insert(id.to_string(), session);
            }
        }
        Ok(())
    }

    /// The strategy a registration records (HS2-NEY1QH). A same-generation renewal keeps
    /// its strategy and refuses a different explicit one; a new generation records the
    /// request or the policy default. The first non-serial strategy persists schema eight,
    /// which every older artifact refuses, so the caller asserts all participants upgraded.
    fn registered_strategy(
        state: &mut State,
        role: Role,
        kept: Option<IntegrationStrategy>,
        request: StrategyRequest,
    ) -> Result<IntegrationStrategy> {
        if role != Role::Integrator {
            ensure!(
                request.requested.is_none() && request.default.is_serial(),
                "only the integrator selects an integration strategy"
            );
            return Ok(IntegrationStrategy::Serial);
        }
        let strategy = match (kept, request.requested) {
            (Some(kept), Some(requested)) => {
                ensure!(
                    kept == requested,
                    "this integrator session runs the {kept} strategy; leave and register a new session to use {requested}"
                );
                kept
            }
            (Some(kept), None) => kept,
            (None, requested) => requested.unwrap_or(request.default),
        };
        if !strategy.is_serial() && state.version < 8 {
            ensure!(
                request.all_participants_upgraded,
                "stop old participants and switch every participant to a schema-eight artifact, then pass --all-participants-upgraded to record the {strategy} strategy"
            );
            state.version = 8;
        }
        Ok(strategy)
    }

    /// The preferences a registration records (HS2-6WFCZR). A statement replaces the whole
    /// set; none keeps a same-generation session's set, so renewals and every wait replay
    /// it; a new generation without one starts empty. A refusal survives only while the
    /// same request is restated. The first non-empty set persists schema nine, which every
    /// older artifact refuses, so the caller asserts all participants upgraded.
    fn registered_preferences(
        state: &mut State,
        role: Role,
        kept: Option<WorkerPreferences>,
        request: PreferenceRequest,
    ) -> Result<WorkerPreferences> {
        if role != Role::Worker {
            ensure!(
                request.set.as_ref().is_none_or(WorkerPreferences::is_empty),
                "only a worker states ticket preferences or requests"
            );
            return Ok(WorkerPreferences::default());
        }
        let preferences = match (request.set, kept) {
            (Some(mut stated), kept) => {
                stated.refusal = kept
                    .and_then(|kept| kept.refusal)
                    .filter(|refusal| stated.requests(&refusal.slug));
                stated
            }
            (None, Some(kept)) => kept,
            (None, None) => WorkerPreferences::default(),
        };
        if !preferences.is_empty() && state.version < preferences::PREFERENCES_SCHEMA {
            ensure!(
                request.all_participants_upgraded,
                "stop old participants and switch every participant to a schema-nine artifact, then pass --all-participants-upgraded to record worker preferences"
            );
            state.version = preferences::PREFERENCES_SCHEMA;
        }
        Ok(preferences)
    }

    /// Record why the assignment authority did not honor a worker's exact pending request
    /// (HS2-6WFCZR). The worker's next wait reports it. Idempotent for the same refusal.
    #[allow(clippy::too_many_arguments)] // HS2-6WFCZR: one exact, authority-checked transition.
    pub fn refuse_request(
        &self,
        authority: &str,
        generation: &str,
        now: i64,
        worker: &str,
        worker_generation: &str,
        slug: &str,
        reason: RefusalReason,
        detail: Option<String>,
    ) -> Result<RequestRefusal> {
        let detail = detail
            .map(|detail| detail.trim().to_owned())
            .filter(|detail| !detail.is_empty());
        if let Some(detail) = &detail {
            ensure!(
                detail.chars().count() <= preferences::MAX_DETAIL_CHARS
                    && !detail.chars().any(char::is_control),
                "refusal detail must be one line of at most {} characters",
                preferences::MAX_DETAIL_CHARS
            );
        }
        self.change(|state| {
            Self::assignment_authority(state, authority, generation, now)?;
            let by = TransitionActor {
                role: match state.authority {
                    Authority::Integrator => Role::Integrator,
                    Authority::Dispatcher => Role::Dispatcher,
                },
                id: authority.to_owned(),
            };
            let session = state
                .workers
                .get_mut(worker)
                .filter(|session| session.generation == worker_generation)
                .ok_or_else(|| anyhow::anyhow!("worker session is not registered"))?;
            ensure!(
                session.preferences.requests(slug),
                "worker {worker} does not currently request {slug}"
            );
            if let Some(existing) = session
                .preferences
                .refusal
                .as_ref()
                .filter(|existing| existing.reason == reason && existing.detail == detail)
            {
                return Ok(existing.clone());
            }
            let refusal = RequestRefusal {
                slug: session.preferences.request.clone().unwrap_or_default(),
                reason,
                detail,
                at: time::OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)?,
                by,
            };
            session.preferences.refusal = Some(refusal.clone());
            Ok(refusal)
        })
    }

    /// The registered integrator session's strategy; serial without one (HS2-NEY1QH).
    pub(crate) fn active_strategy(state: &State) -> IntegrationStrategy {
        state
            .integrator
            .as_ref()
            .map_or(IntegrationStrategy::Serial, |s| s.strategy)
    }

    fn integrator(
        state: &State,
        id: &str,
        generation: &str,
        now: i64,
    ) -> std::result::Result<(), CoordinationError> {
        if state
            .integrator
            .as_ref()
            .is_some_and(|s| s.id == id && s.generation == generation && s.live(now))
        {
            Ok(())
        } else {
            Err(CoordinationError::Conflict(
                "register or renew the exact integrator session first".into(),
            ))
        }
    }

    /// Reserve an exact assignment as the role holding assignment authority: the
    /// integrator in legacy mode, otherwise the dispatcher (HS2-TWZW7X).
    pub fn assign(
        &self,
        authority: &str,
        generation: &str,
        now: i64,
        assignment: Assignment,
    ) -> Result<Assignment> {
        self.assign_verified(
            authority,
            generation,
            &|| now,
            assignment,
            Box::new(|_, _| Ok(())),
        )
    }

    /// Reserve with `check` evaluated at the serialized reservation boundary: under the
    /// selected source's ticket transaction, then the state lock (the order review returns
    /// use), after the current authority is verified. A concurrent authority switch,
    /// dependency reopen, or claim cannot slip between the checks and the reservation.
    ///
    /// `clock` is sampled inside that boundary and again after ticket validation, before the
    /// final authority and worker availability checks. Neither lock contention nor validation
    /// that outlasts a session can authorize a reservation or replay (HS2-TWZW7X).
    pub fn assign_verified(
        &self,
        authority: &str,
        generation: &str,
        clock: &dyn Fn() -> i64,
        assignment: Assignment,
        check: ReservationCheck<'_>,
    ) -> Result<Assignment> {
        self.assign_recorded(
            authority,
            generation,
            clock,
            assignment,
            check,
            Box::new(|_, _, _| Ok(())),
        )
    }

    /// [`Self::assign_verified`] that also writes `record` inside the reservation's own
    /// lock session, after the assignment is in the pool and before it is persisted.
    pub fn assign_recorded(
        &self,
        authority: &str,
        generation: &str,
        clock: &dyn Fn() -> i64,
        assignment: Assignment,
        check: ReservationCheck<'_>,
        record: ReservationRecord<'_>,
    ) -> Result<Assignment> {
        ensure!(
            assignment.base.len() == 40 && assignment.base.bytes().all(|c| c.is_ascii_hexdigit()),
            CoordinationError::Invalid("base must be a full shipping SHA".into())
        );
        ensure!(
            !assignment.id.is_empty()
                && assignment.phase == Phase::Offered
                && assignment.commit.is_none()
                && assignment.handoff.is_none()
                && assignment.suspension.is_none()
                && assignment.suspension_history.is_empty()
                && assignment.transitions.is_empty(),
            "new assignment must be an offered operation id"
        );
        ensure!(
            !assignment.ticket.connection_id.is_empty() && !assignment.ticket.native_id.is_empty(),
            "qualified ticket reference required"
        );
        let scope = scope::normalized_scope(&assignment.scope)?;
        let assignment = Assignment {
            scope,
            ..assignment
        };
        let local_store = if self
            .source
            .join(hotsheet_ticketing::STORE_METADATA_FILE)
            .exists()
        {
            Some(FsStore::open_without_maintenance(&self.source)?)
        } else {
            None
        };
        let reserve = || {
            self.change(|state| {
                let now = clock();
                Self::assignment_authority(state, authority, generation, now)?;
                ensure!(
                    state.stopped.is_none(),
                    "coordination run is stopped; resume explicitly"
                );
                check(state, state.assignments.get(&assignment.id))?;
                // Ticket reads may themselves outlast availability while both locks are held.
                // Replays also require the current authority to remain live at this boundary.
                let now = clock();
                Self::assignment_authority(state, authority, generation, now)?;
                if let Some(existing) = state.assignments.get(&assignment.id) {
                    ensure!(
                        existing.worker == assignment.worker
                            && existing.generation == assignment.generation
                            && existing.ticket == assignment.ticket
                            && existing.slug == assignment.slug
                            && existing.base == assignment.base
                            && existing.return_route == assignment.return_route
                            && existing.scope == assignment.scope,
                        "operation id already refers to a different assignment"
                    );
                    let existing = existing.clone();
                    record(self, state, &existing)?;
                    return Ok(existing);
                }
                Self::dispatch_rules(state, &assignment)?;
                Self::preference_rules(state, local_store.as_ref(), &assignment)?;
                ensure!(
                    state
                        .workers
                        .get(&assignment.worker)
                        .is_some_and(|s| s.generation == assignment.generation && s.live(now)),
                    "worker is not currently available"
                );
                ensure!(
                    state.active_assignment(&assignment.worker).is_none(),
                    "worker already has an active assignment"
                );
                ensure!(
                    !state
                        .assignments
                        .values()
                        .any(|a| a.ticket == assignment.ticket
                            && a.phase.pending()
                            && !a.returned_for_review()),
                    "ticket already assigned or awaiting integration/CI"
                );
                let mut offered = assignment.clone();
                offered.record_transition(
                    TransitionKind::Offered,
                    time::OffsetDateTime::now_utc(),
                    match state.authority {
                        Authority::Integrator => Role::Integrator,
                        Authority::Dispatcher => Role::Dispatcher,
                    },
                    authority,
                )?;
                state
                    .assignments
                    .insert(offered.id.clone(), offered.clone());
                Self::consume_planned_assignment(state, &offered);
                // HS2-6WFCZR: an honored request is consumed with its refusal.
                if let Some(session) = state.workers.get_mut(&offered.worker)
                    && session.preferences.requests(&offered.slug)
                {
                    session.preferences.request = None;
                    session.preferences.refusal = None;
                }
                record(self, state, &offered)?;
                Ok(offered)
            })
        };
        match &local_store {
            Some(store) => store.with_ticket_transaction(reserve),
            None => reserve(),
        }
    }

    /// A worker's strict filters are enforced at the reservation boundary from a fresh
    /// ticket read (HS2-6WFCZR); preferences never widen what any other rule allows.
    fn preference_rules(
        state: &State,
        store: Option<&FsStore>,
        assignment: &Assignment,
    ) -> Result<()> {
        let Some(preferences) = state
            .workers
            .get(&assignment.worker)
            .map(|session| &session.preferences)
            .filter(|preferences| preferences.is_strict())
        else {
            return Ok(());
        };
        let store = store
            .filter(|store| assignment.ticket.connection_id == git_connection_id(store))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "worker {} states strict ticket preferences, which cannot be checked for this ticket source",
                    assignment.worker
                )
            })?;
        let ticket = store.read_ticket(&assignment.ticket.native_id.parse()?)?;
        ensure!(
            preferences.admits(&ticket),
            "{} does not match worker {}'s strict preferences ({}); the dispatcher must not override them",
            assignment.slug,
            assignment.worker,
            preferences.strict_summary()
        );
        Ok(())
    }

    pub fn worker_transition(
        &self,
        worker: &str,
        generation: &str,
        id: &str,
        phase: Phase,
        commit: Option<String>,
    ) -> Result<()> {
        self.worker_handoff_transition(
            worker,
            generation,
            id,
            phase,
            commit.map(|commit| HandoffEvidence::Code { commit }),
        )
    }

    pub fn worker_findings_transition(
        &self,
        worker: &str,
        generation: &str,
        id: &str,
        note_id: String,
    ) -> Result<()> {
        self.worker_handoff_transition(
            worker,
            generation,
            id,
            Phase::Handoff,
            Some(HandoffEvidence::Findings { note_id }),
        )
    }

    /// HS2-TRP2MJ: record the worktree the worker does an assignment's work in, so an
    /// orchestrator's safe-point check counts only that worktree's uncommitted work for
    /// it. Only the assignment's own session records it, while the assignment is
    /// unfinished; the same path again changes nothing.
    pub fn worker_worktree(
        &self,
        worker: &str,
        generation: &str,
        id: &str,
        path: String,
    ) -> Result<()> {
        ensure!(
            Path::new(&path).is_absolute()
                && path.len() <= 4096
                && !path.chars().any(char::is_control),
            "worktree must be a bounded absolute path"
        );
        if self
            .state()?
            .assignments
            .get(id)
            .is_some_and(|a| a.worker == worker && a.worktree.as_deref() == Some(path.as_str()))
        {
            return Ok(());
        }
        self.change(|state| {
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| anyhow::anyhow!("unknown assignment"))?;
            ensure!(
                a.worker == worker && a.generation == generation,
                "assignment belongs to another session"
            );
            ensure!(a.phase.pending(), "the assignment is done");
            a.worktree = Some(path);
            Ok(())
        })
    }

    fn worker_handoff_transition(
        &self,
        worker: &str,
        generation: &str,
        id: &str,
        phase: Phase,
        handoff: Option<HandoffEvidence>,
    ) -> Result<()> {
        self.change(|state| {
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| anyhow::anyhow!("unknown assignment"))?;
            ensure!(
                a.worker == worker && a.generation == generation,
                "assignment belongs to another session"
            );
            if phase == a.phase && handoff == a.handoff {
                return Ok(());
            }
            ensure!(
                matches!(
                    (a.phase, phase),
                    (Phase::Offered, Phase::Accepted)
                        | (Phase::Accepted, Phase::Handoff)
                        | (Phase::Offered | Phase::Accepted, Phase::Blocked)
                ),
                "invalid worker transition"
            );
            if phase == Phase::Handoff {
                match handoff.as_ref() {
                    Some(HandoffEvidence::Code { commit }) => ensure!(
                        commit.len() == 40 && commit.bytes().all(|c| c.is_ascii_hexdigit()),
                        "code handoff requires full verified commit SHA"
                    ),
                    Some(HandoffEvidence::Findings { note_id }) => {
                        let _ = hotsheet_model::Ulid::from_string(note_id)?;
                    }
                    None => anyhow::bail!("handoff requires a code commit or findings note"),
                }
            } else {
                ensure!(handoff.is_none(), "evidence is only recorded with handoff");
            }
            a.commit = match handoff.as_ref() {
                Some(HandoffEvidence::Code { commit }) => Some(commit.clone()),
                _ => None,
            };
            a.phase = phase;
            a.handoff = handoff;
            a.record_transition(
                phase.into(),
                time::OffsetDateTime::now_utc(),
                Role::Worker,
                worker,
            )?;
            Ok(())
        })
    }

    pub fn mark(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        id: &str,
        phase: Phase,
    ) -> Result<()> {
        // HS2-2SJPCH: provisional work enters integration only as its rule allows. A pool
        // without a speculation ledger is not read here at all.
        if phase == Phase::Integrating {
            self.speculation_integration_rule(id)?;
        }
        self.change_batches(|state, ledger| {
            Self::integrator(state, integrator, generation, now)?;
            ensure!(
                phase != Phase::SuspendedIntegration,
                "use suspend-integration with exact prerequisite and failed-gate evidence"
            );
            if matches!(phase, Phase::Integrating | Phase::Verifying)
                && Self::active_strategy(state).rules().exclusive_integration
            {
                ensure!(
                    !state
                        .assignments
                        .values()
                        .any(|a| a.id != id
                            && matches!(a.phase, Phase::Integrating | Phase::Verifying)),
                    "another ticket is integrating or verifying; serialize integrator work"
                );
            }
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| anyhow::anyhow!("unknown assignment"))?;
            if phase == Phase::Integrating {
                ensure!(
                    matches!(a.handoff, Some(HandoffEvidence::Code { .. })),
                    "only code handoffs enter integration"
                );
            }
            if phase == Phase::Verifying {
                ensure!(
                    matches!(a.handoff, Some(HandoffEvidence::Findings { .. })),
                    "only findings handoffs enter verification"
                );
            }
            if phase == Phase::Ci {
                ensure!(
                    matches!(a.handoff, Some(HandoffEvidence::Code { .. })),
                    "only code handoffs enter CI"
                );
            }
            ensure!(
                !a.returned_for_review(),
                "review-returned handoff is preserved; integrate its correction assignment instead"
            );
            // HS2-9G0M3V: a batch member moves with its batch and completes only once the
            // batch is green, or red with a follow-up for every failure.
            Self::batch_mark_rule(ledger, id, a.phase, phase)?;
            ensure!(
                a.phase == phase
                    || matches!(
                        (a.phase, phase),
                        (Phase::Handoff, Phase::Verifying)
                            | (Phase::Verifying, Phase::Done)
                            | (Phase::Handoff, Phase::Integrating)
                            | (Phase::Integrating, Phase::Ci)
                            | (Phase::Ci, Phase::Done)
                            | (Phase::Ci, Phase::Integrating)
                            | (Phase::Blocked, Phase::Done)
                    ),
                "invalid integrator transition"
            );
            if a.phase != phase {
                a.phase = phase;
                a.record_transition(
                    phase.into(),
                    time::OffsetDateTime::now_utc(),
                    Role::Integrator,
                    integrator,
                )?;
            }
            Ok(())
        })
    }

    /// Park an unpushed integration after an independent failed local gate. The exact
    /// integrator alone may release the main-mutation fence, and only after recording
    /// the current main commit and prerequisite evidence (HS2-2D3099).
    #[allow(clippy::too_many_arguments)] // HS2-2D3099: one fenced durable transition with explicit evidence.
    pub fn suspend_integration(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        id: &str,
        evidence: IntegrationSuspension,
        all_participants_upgraded: bool,
    ) -> Result<()> {
        ensure!(
            valid_full_sha(&evidence.main_commit),
            "suspended integration requires a full main commit SHA"
        );
        ensure!(
            !evidence.prerequisite.connection_id.is_empty()
                && !evidence.prerequisite.native_id.is_empty(),
            "prerequisite must be a qualified ticket reference"
        );
        let _ = hotsheet_model::Ulid::from_string(&evidence.failure_note)?;
        ensure!(
            evidence.resumed.is_none(),
            "a new suspension cannot carry a prior resumption"
        );
        self.change_batches(|state, ledger| {
            Self::integrator(state, integrator, generation, now)?;
            if let Some(batch) = ledger.batch_of(id) {
                bail!(
                    "assignment {id} belongs to batch {}; abort the batch instead of suspending one member",
                    batch.id
                );
            }
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| anyhow::anyhow!("unknown assignment"))?;
            if a.phase == Phase::SuspendedIntegration && a.suspension.as_ref() == Some(&evidence) {
                return Ok(());
            }
            ensure!(a.phase == Phase::Integrating, "only an integrating code handoff can be suspended");
            ensure!(
                matches!(a.handoff, Some(HandoffEvidence::Code { .. })),
                "suspension requires a verified code handoff"
            );
            ensure!(
                a.ticket != evidence.prerequisite,
                "the prerequisite must be a different ticket"
            );
            ensure!(
                state.version >= 6 || all_participants_upgraded,
                "stop old participants and switch every participant to a schema-six artifact, then pass --all-participants-upgraded"
            );
            state.version = state.version.max(6);
            a.phase = Phase::SuspendedIntegration;
            if let Some(previous) = a.suspension.replace(evidence) {
                ensure!(
                    previous.resumed.is_some(),
                    "a previous suspension must have a gate receipt before another suspension"
                );
                a.suspension_history.push(previous);
            }
            a.record_transition(
                TransitionKind::SuspendedIntegration,
                time::OffsetDateTime::now_utc(),
                Role::Integrator,
                integrator,
            )?;
            Ok(())
        })
    }

    /// Resume only after a prerequisite gate has been verified by the CLI. Suspended
    /// assignments do not hold the main fence; the transition reacquires it atomically.
    pub fn resume_integration(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        id: &str,
        gate: PrerequisiteGate,
    ) -> Result<()> {
        ensure!(
            valid_full_sha(&gate.main_commit) && valid_full_sha(&gate.tree),
            "resumption requires full main commit and passed tree SHAs"
        );
        let _ = hotsheet_model::Ulid::from_string(&gate.evidence_note)?;
        self.change(|state| {
            Self::integrator(state, integrator, generation, now)?;
            ensure!(
                !Self::active_strategy(state).rules().exclusive_integration
                    || !state.assignments.values().any(|a| {
                        a.id != id && matches!(a.phase, Phase::Integrating | Phase::Verifying)
                    }),
                "another ticket is integrating or verifying; serialize integrator work"
            );
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| anyhow::anyhow!("unknown assignment"))?;
            let suspension = a.suspension.as_mut().ok_or_else(|| {
                anyhow::anyhow!("assignment has no preserved integration suspension")
            })?;
            if a.phase == Phase::Integrating && suspension.resumed.as_ref() == Some(&gate) {
                return Ok(());
            }
            ensure!(
                a.phase == Phase::SuspendedIntegration,
                "only suspended integration can resume"
            );
            ensure!(
                gate.main_commit != suspension.main_commit,
                "prerequisite gate must cover a newer main commit"
            );
            suspension.resumed = Some(gate);
            a.phase = Phase::Integrating;
            a.record_transition(
                TransitionKind::Integrating,
                time::OffsetDateTime::now_utc(),
                Role::Integrator,
                integrator,
            )?;
            Ok(())
        })
    }

    pub fn finish(&self, integrator: &str, generation: &str, now: i64, reason: &str) -> Result<()> {
        ensure!(
            matches!(reason, "drained" | "blocked"),
            "finish reason must be drained or blocked"
        );
        let snapshot = self.snapshot(now)?;
        ensure!(
            snapshot.live_claims.is_empty(),
            "live ticket claims remain in flight, including tickets outside Up Next"
        );
        if reason == "drained" {
            ensure!(
                snapshot.uncovered_sources.is_empty(),
                "additional enabled ticket sources are not covered by the local queue adapter"
            );
        }
        if let Some(queue) = &snapshot.local_queue {
            if reason == "drained" {
                ensure!(queue.is_empty(), "Up Next is not drained");
            }
            ensure!(
                !queue.iter().any(|t| t.claimed_by.is_some()
                    || t.phase == Some(hotsheet_model::StartedPhase::FinalTesting)),
                "ticket work or CI remains in flight"
            );
        } else {
            ensure!(
                reason != "drained",
                "provider queue cannot be declared drained without its query/event adapter"
            );
        }
        // HS2-V9BXWF: an assignment whose selected-source ticket is closed is terminal
        // for `finish`, including review-returned and findings handoffs.
        let finished: std::collections::HashSet<&str> = snapshot
            .finished_assignments
            .iter()
            .map(String::as_str)
            .collect();
        self.change(|state| {
            Self::integrator(state, integrator, generation, now)?;
            ensure!(
                !state
                    .assignments
                    .values()
                    .any(|a| !finished.contains(a.id.as_str())
                        && matches!(
                            a.phase,
                            Phase::Offered
                                | Phase::Accepted
                                | Phase::Handoff
                                | Phase::Verifying
                                | Phase::Integrating
                                | Phase::SuspendedIntegration
                                | Phase::Ci
                        )),
                "work or CI remains in flight"
            );
            state.stopped = Some(reason.into());
            Ok(())
        })
    }

    /// Resolve an interrupted reservation only after preserving and inspecting artifacts.
    /// Expiry alone never dispatches the same ticket to another worker (HS2-76VMYG).
    pub fn recover(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        id: &str,
        evidence_note: &str,
    ) -> Result<()> {
        let _ = hotsheet_model::Ulid::from_string(evidence_note)?;
        self.change(|state| {
            Self::integrator(state, integrator, generation, now)?;
            let a = state
                .assignments
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("unknown assignment"))?;
            ensure!(
                matches!(a.phase, Phase::Offered | Phase::Accepted),
                "only an interrupted worker reservation can be recovered"
            );
            ensure!(
                !state
                    .workers
                    .get(&a.worker)
                    .is_some_and(|s| s.generation == a.generation && s.live(now)),
                "worker availability is still live"
            );
            let a = state
                .assignments
                .get_mut(id)
                .expect("assignment checked above");
            a.phase = Phase::Blocked;
            a.recovery_note = Some(evidence_note.into());
            a.record_transition(
                TransitionKind::Blocked,
                time::OffsetDateTime::now_utc(),
                Role::Integrator,
                integrator,
            )?;
            Ok(())
        })
    }

    pub fn resume(&self) -> Result<()> {
        self.change(|state| {
            state.stopped = None;
            Ok(())
        })
    }

    pub fn leave(&self, role: Role, id: &str, generation: &str) -> Result<()> {
        self.change(|state| {
            match role {
                Role::Integrator => {
                    if state
                        .integrator
                        .as_ref()
                        .is_some_and(|s| s.id == id && s.generation == generation)
                    {
                        state.integrator = None;
                    }
                }
                Role::Dispatcher => {
                    if state
                        .dispatcher
                        .as_ref()
                        .is_some_and(|s| s.id == id && s.generation == generation)
                    {
                        state.dispatcher = None;
                    }
                }
                Role::Worker => {
                    if state
                        .workers
                        .get(id)
                        .is_some_and(|s| s.generation == generation)
                    {
                        state.workers.remove(id);
                    }
                }
            }
            Ok(())
        })
    }
}
