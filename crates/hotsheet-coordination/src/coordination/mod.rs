//! Durable, same-project local mailboxes and event waits (HS2-76VMYG).
//! Assignment is a reservation, not a ticket claim or permission to integrate.

macro_rules! ensure_coordination {
    ($condition:expr, $error:expr $(,)?) => {
        if !($condition) {
            return Err($error);
        }
    };
    (@convert $condition:expr, $error:expr $(,)?) => {
        ensure_coordination!($condition, From::from($error));
    };
}

mod assignment;
mod authority;
#[cfg(test)]
mod authority_tests;
pub mod batch;
pub mod batch_rebuild;
#[cfg(test)]
mod batch_rebuild_tests;
pub mod batch_replay;
#[cfg(test)]
mod batch_replay_tests;
pub mod batch_staged;
#[cfg(test)]
mod batch_staged_tests;
#[cfg(test)]
mod batch_tests;
pub mod checkout_location;
#[cfg(test)]
mod checkout_location_tests;
#[cfg(test)]
mod completion_abandonment_tests;
#[cfg(test)]
mod completion_admission_tests;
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
pub mod pull_request;
pub mod release_train;
#[cfg(test)]
mod release_train_tests;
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
#[cfg(test)]
mod source_coverage_tests;
mod source_support;
#[cfg(test)]
mod source_support_tests;
pub mod speculation;
pub mod speculation_api;
pub mod speculation_runtime;
#[cfg(test)]
mod speculation_tests;
pub mod starvation;
pub mod strategy;
#[cfg(test)]
mod strategy_tests;
#[cfg(test)]
mod tests;
mod wait;
mod worker_shipping;
pub mod worker_view;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use hotsheet_ticketing::{FileLock, FsStore, TicketRef, checkouts, git_connection_id, ops};
use sha2::{Digest, Sha256};

pub use assignment::DirectAssignment;
pub use authority::{CAPABILITIES, Capabilities};
pub use contract::{
    Assignment, AssignmentTransition, Authority, COMPLETION_ADMISSION_SCHEMA, CoverageGap,
    CoverageGapReason, HandoffEvidence, IntegrationReport, IntegrationSuspension, NextPlanEntry,
    Phase, PlanEvent, PlanEventKind, PlannedTicket, PrerequisiteGate, ReturnRoute, Role, Session,
    Snapshot, State, TransitionActor, TransitionKind, WaitRequest,
};
pub use development_strategy::{DevelopmentPolicy, DevelopmentPreset};
pub use error::CoordinationError;
pub use identity::{IdentityReport, IdentityStatus};
pub use preferences::{
    PreferenceRequest, RefusalReason, RequestRefusal, TicketFilter, WorkerMatch, WorkerPreferences,
};
pub use retire::{RetiredAssignment, RetirementReport, SkippedRetirement};
pub use strategy::{IntegrationStrategy, StrategyPolicy, StrategyRequest};
pub use worker_shipping::{IntegrationRecord, read_integration_records};

/// HS2-SFQ7C0: what `finish drained` reads once from a covered external source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalQueueState {
    /// Native ids of the source's open Up Next tickets.
    pub up_next: Vec<String>,
    /// Targets of live process claims on its bound claim backend.
    pub live_claims: Vec<String>,
}

/// HS2-SFQ7C0: the one-shot read `finish drained` makes of each covered external source
/// (its Up Next query and bound-backend claims). Snapshots and waits never call it, so
/// no provider is read on a timer. An error refuses `drained`.
pub trait ExternalQueueProbe {
    fn read(&self, connection_id: &str) -> Result<ExternalQueueState, String>;
}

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
    /// HS2-HQJTR6: an in-process stream that replaces the platform's for this coordinator's
    /// waits, so a test holds and releases events as a backlogged `fseventsd` does.
    #[cfg(test)]
    pub(crate) stream: std::sync::Mutex<Option<hotsheet_jobs::watch::InProcessStream>>,
    /// HS2-6YGPF9: where every durable pool write wakes this pool's waiters directly.
    wake: hotsheet_jobs::wake::WakeChannel,
    /// HS2-6YGPF9: whether this coordinator's waits listen on [`Self::wake`]; a test of the
    /// file-event path alone (the HS2-HQJTR6 re-check) turns it off.
    #[cfg(test)]
    pub(crate) producer_wake: std::sync::atomic::AtomicBool,
    /// HS2-F27PB6: the checkout root this process reports with every registration, from
    /// its working directory; `None` reports nothing and keeps a renewal's recorded root.
    session_checkout: Option<String>,
}

/// Fresh reservation checks run under the ticket transaction and state lock, after the
/// current assignment authority is verified: the state and any replayed operation.
pub type ReservationCheck<'a, E = CoordinationError> =
    Box<dyn FnOnce(&State, Option<&Assignment>) -> Result<(), E> + 'a>;

/// HS2-26JAEN: what a reservation records beside the pool, run under the same lock as
/// the reservation itself (also for a replay), so no reader sees one without the other.
pub type ReservationRecord<'a, E = CoordinationError> =
    Box<dyn FnOnce(&Coordinator, &State, &Assignment) -> Result<(), E> + 'a>;

fn valid_full_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl Coordinator {
    /// Idempotent local setup. The directory is under the shipping checkout's private
    /// git directory, so worker worktrees share it and no local path enters a commit.
    pub fn open(project: &Path, source: &Path) -> Result<Self, CoordinationError> {
        Self::open_with_registry_home(project, source, hotsheet_plugins::hotsheet_home())
    }

    /// Use the host's injected machine home for registered checkout lookups.
    /// A server must not consult a process-global checkout registry (HS2-DBECD0).
    pub fn open_with_registry_home(
        project: &Path,
        source: &Path,
        registry_home: PathBuf,
    ) -> Result<Self, CoordinationError> {
        let this = Self::locate(project, source, registry_home)?;
        this.change_transaction::<_, CoordinationError>(|_| Ok(()))?;
        Ok(this)
    }

    /// Resolve the shipping checkout, pool directory and current ids without reading the pool.
    fn locate(
        project: &Path,
        source: &Path,
        registry_home: PathBuf,
    ) -> Result<Self, CoordinationError> {
        let project = hotsheet_sync::paths::canonicalize(project)?;
        let output = hotsheet_ticketing::git::launch("git")
            .arg("-C")
            .arg(&project)
            .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .output()?;
        if !output.status.success() {
            return Err(CoordinationError::Invalid(
                "project must be a code Git checkout".into(),
            ));
        }
        let common = String::from_utf8(output.stdout)
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
        let common = PathBuf::from(common.trim());
        let shipping = common
            .parent()
            .ok_or_else(|| CoordinationError::Conflict("missing shipping checkout".into()))?;
        let project_id = checkouts::checkout_id(shipping)?;
        let directory = common.join("hotsheet-coordination");
        fs::create_dir_all(&directory)?;
        let source = hotsheet_sync::paths::canonicalize(source)?;
        Ok(Self {
            wake: hotsheet_jobs::wake::WakeChannel::for_path(&directory),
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
            #[cfg(test)]
            stream: std::sync::Mutex::new(None),
            #[cfg(test)]
            producer_wake: std::sync::atomic::AtomicBool::new(true),
            session_checkout: None,
        })
    }

    /// Report `root` as the checkout of every session this coordinator registers or renews
    /// (HS2-F27PB6). Readers validate it with [`checkout_location`] before showing it.
    #[must_use]
    pub fn with_session_checkout(mut self, root: Option<&Path>) -> Self {
        self.session_checkout = root.map(|root| root.to_string_lossy().into_owned());
        self
    }

    /// The pool's Git common directory, the identity a reported checkout must share.
    pub fn git_common_dir(&self) -> &Path {
        self.directory.parent().unwrap_or(&self.directory)
    }

    fn lock(&self) -> Result<FileLock, CoordinationError> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join("state.lock"))?;
        Ok(FileLock::acquire(file)?)
    }

    fn persist_pool_json(
        &self,
        value: &impl serde::Serialize,
        path: &Path,
    ) -> Result<(), CoordinationError> {
        let mut temporary = tempfile::NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer_pretty(&mut temporary, value)?;
        temporary.write_all(b"\n")?;
        temporary.as_file().sync_all()?;
        hotsheet_sync::files::persist(temporary, path)?;
        // HS2-6YGPF9: once durable, wake this pool's waiters directly as well, so a waiter
        // whose proven file-event stream has since fallen behind still reads the change.
        // Best-effort: it never fails or blocks the write.
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            self.wake.notify(name);
        }
        Ok(())
    }

    fn change_transaction<T, E: From<CoordinationError>>(
        &self,
        update: impl FnOnce(&mut State) -> Result<T, E>,
    ) -> Result<T, E> {
        let _lock = self.lock()?;
        let path = self.directory.join("state.json");
        let mut state = match fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice::<State>(&bytes).map_err(CoordinationError::from)?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                State::new(self.project_id.clone(), self.source_id.clone())
            }
            Err(error) => return Err(CoordinationError::from(error).into()),
        };
        // HS2-TWZW7X: schema four is read and written only once the live integrator has
        // explicitly enabled dispatcher authority; schema five only once it has published
        // reviewed shared documents (HS2-YHYNJ6); schema six only after the live
        // integrator suspends a gate-blocked integration (HS2-2D3099); schema eight only once
        // an integrator records a non-serial strategy (HS2-NEY1QH); schema nine only once a
        // worker states ticket preferences (HS2-6WFCZR). Newer is refused.
        // schema ten only once a worker hands off an admitted managed completion
        // (HS2-H1CBM8).
        if !matches!(state.version, 1..=contract::COMPLETION_ADMISSION_SCHEMA) {
            return Err(CoordinationError::UnsupportedVersion(format!(
                "incompatible coordination state: pool schema {} is not supported by this executable; upgrade hotsheet-cli on this machine before using this pool",
                state.version,
            ))
            .into());
        }
        let before = state.clone();
        // HS2-67N8SJ: a pool whose ids predate a proven checkout or store move follows it
        // here, under the lock; any other id mismatch is refused naming the repair command.
        let migration = self.reconcile_identity(&mut state)?;
        if state.version == 1 {
            for assignment in state.assignments.values_mut() {
                if let Some(commit) = assignment.commit.as_ref() {
                    assignment.handoff = Some(HandoffEvidence::Code {
                        commit: commit.clone(),
                        completion_operation: None,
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
            self.persist_pool_json(&state, &path)?;
        }
        if let Some(line) = migration {
            self.record_migration(&line)?;
        }
        Ok(result)
    }

    /// The checkout this coordinator uses to review and fetch handoffs.
    pub fn project(&self) -> &Path {
        &self.project
    }

    pub fn state(&self) -> Result<State, CoordinationError> {
        self.change_transaction(|state| Ok(state.clone()))
    }

    pub fn register(
        &self,
        role: Role,
        id: &str,
        generation: &str,
        now: i64,
        lease: i64,
        return_route: ReturnRoute,
    ) -> Result<(), CoordinationError> {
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
    ) -> Result<(), CoordinationError> {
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
    ) -> Result<(), CoordinationError> {
        Self::valid_registration(id, generation, lease)?;
        self.change_transaction(|state| {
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
                self.session_checkout.clone(),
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
    ) -> Result<bool, CoordinationError> {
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
    ) -> Result<bool, CoordinationError> {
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
    ) -> Result<bool, CoordinationError> {
        Self::valid_registration(id, generation, lease)?;
        self.change_transaction(|state| {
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
                self.session_checkout.clone(),
            )?;
            Ok(true)
        })
    }

    fn valid_registration(id: &str, generation: &str, lease: i64) -> Result<(), CoordinationError> {
        if id.trim().is_empty() || id.len() > 256 {
            return Err(CoordinationError::Invalid("invalid session id".into()));
        }
        if generation.trim().is_empty() || generation.len() > 256 {
            return Err(CoordinationError::Invalid(
                "invalid session generation".into(),
            ));
        }
        if !(10..=3600).contains(&lease) {
            return Err(CoordinationError::Invalid(
                "availability lease must be 10..3600 seconds".into(),
            ));
        }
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
        checkout: Option<String>,
    ) -> Result<(), CoordinationError> {
        if role == Role::Worker
            && let Some(a) = state.active_assignment(id)
            && a.generation != generation
        {
            return Err(CoordinationError::Conflict(
                "stale assignment requires explicit recovery; do not overwrite its worktree".into(),
            ));
        }
        let previous = match role {
            Role::Integrator => state.integrator.as_ref(),
            Role::Dispatcher => state.dispatcher.as_ref(),
            Role::Worker => state.workers.get(id),
        };
        if let Some(previous) = previous {
            if previous.live(now) && (previous.id != id || previous.generation != generation) {
                return Err(CoordinationError::Conflict(
                    "another live session holds this role/worker identity".into(),
                ));
            }
            if role == Role::Worker
                && previous.generation != generation
                && state.active_assignment(id).is_some()
            {
                return Err(CoordinationError::Conflict(
                    "stale assignment requires explicit recovery; do not overwrite its worktree"
                        .into(),
                ));
            }
        }
        let same = previous.filter(|p| p.id == id && p.generation == generation);
        let kept = same.map(|p| p.strategy);
        let kept_preferences = same.map(|p| p.preferences.clone());
        // HS2-F27PB6: a report replaces the root; none keeps a same-generation renewal's.
        let checkout = checkout.or_else(|| same.and_then(|p| p.checkout.clone()));
        let strategy = Self::registered_strategy(state, role, kept, strategy)?;
        let preferences = Self::registered_preferences(state, role, kept_preferences, preferences)?;
        let session = Session {
            id: id.to_string(),
            generation: generation.to_string(),
            expires_at: now + lease,
            return_route,
            strategy,
            preferences,
            checkout,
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
    ) -> Result<IntegrationStrategy, CoordinationError> {
        if role != Role::Integrator {
            if request.requested.is_some() || !request.default.is_serial() {
                return Err(CoordinationError::Conflict(
                    "only the integrator selects an integration strategy".into(),
                ));
            }
            return Ok(IntegrationStrategy::Serial);
        }
        let strategy = match (kept, request.requested) {
            (Some(kept), Some(requested)) => {
                if kept != requested {
                    return Err(CoordinationError::Conflict(format!(
                        "this integrator session runs the {kept} strategy; leave and register a new session to use {requested}"
                    )));
                }
                kept
            }
            (Some(kept), None) => kept,
            (None, requested) => requested.unwrap_or(request.default),
        };
        if !strategy.is_serial() && state.version < 8 {
            if !request.all_participants_upgraded {
                return Err(CoordinationError::Conflict(format!(
                    "stop old participants and switch every participant to a schema-eight artifact, then pass --all-participants-upgraded to record the {strategy} strategy"
                )));
            }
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
    ) -> Result<WorkerPreferences, CoordinationError> {
        if role != Role::Worker {
            if request.set.as_ref().is_some_and(|set| !set.is_empty()) {
                return Err(CoordinationError::Conflict(
                    "only a worker states ticket preferences or requests".into(),
                ));
            }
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
            if !request.all_participants_upgraded {
                return Err(CoordinationError::Conflict(
                    "stop old participants and switch every participant to a schema-nine artifact, then pass --all-participants-upgraded to record worker preferences"
                        .into(),
                ));
            }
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
    ) -> Result<RequestRefusal, CoordinationError> {
        let detail = detail
            .map(|detail| detail.trim().to_owned())
            .filter(|detail| !detail.is_empty());
        if detail.as_ref().is_some_and(|detail| {
            detail.chars().count() > preferences::MAX_DETAIL_CHARS
                || detail.chars().any(char::is_control)
        }) {
            return Err(CoordinationError::Invalid(format!(
                "refusal detail must be one line of at most {} characters",
                preferences::MAX_DETAIL_CHARS
            )));
        }
        self.change_transaction(|state| {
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
                .ok_or_else(|| {
                    CoordinationError::Conflict("worker session is not registered".into())
                })?;
            ensure_coordination!(
                session.preferences.requests(slug),
                CoordinationError::Conflict(format!(
                    "worker {worker} does not currently request {slug}"
                ))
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
                    .format(&time::format_description::well_known::Rfc3339)
                    .map_err(|error| CoordinationError::Conflict(error.to_string()))?,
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
    ) -> Result<Assignment, CoordinationError> {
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
    pub fn assign_verified<E: From<CoordinationError> + From<hotsheet_ticketing::StoreError>>(
        &self,
        authority: &str,
        generation: &str,
        clock: &dyn Fn() -> i64,
        assignment: Assignment,
        check: ReservationCheck<'_, E>,
    ) -> Result<Assignment, E> {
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
    pub fn assign_recorded<E: From<CoordinationError> + From<hotsheet_ticketing::StoreError>>(
        &self,
        authority: &str,
        generation: &str,
        clock: &dyn Fn() -> i64,
        assignment: Assignment,
        check: ReservationCheck<'_, E>,
        record: ReservationRecord<'_, E>,
    ) -> Result<Assignment, E> {
        ensure_coordination!(@convert
            valid_full_sha(&assignment.base),
            CoordinationError::Invalid("base must be a full shipping SHA".into())
        );
        ensure_coordination!(@convert
            !assignment.id.is_empty()
                && assignment.phase == Phase::Offered
                && assignment.commit.is_none()
                && assignment.handoff.is_none()
                && assignment.suspension.is_none()
                && assignment.suspension_history.is_empty()
                && assignment.transitions.is_empty(),
            CoordinationError::Conflict("new assignment must be an offered operation id".into())
        );
        ensure_coordination!(@convert
            !assignment.ticket.connection_id.is_empty() && !assignment.ticket.native_id.is_empty(),
            CoordinationError::Conflict("qualified ticket reference required".into())
        );
        let scope = scope::normalized_scope(&assignment.scope)
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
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
        let reserve =
            || {
                self.change_transaction(|state| {
                let now = clock();
                Self::assignment_authority(state, authority, generation, now)?;
                ensure_coordination!(@convert
                    state.stopped.is_none(),
                    CoordinationError::Conflict(
                        "coordination run is stopped; resume explicitly".into()
                    )
                );
                check(state, state.assignments.get(&assignment.id))?;
                // Ticket reads may themselves outlast availability while both locks are held.
                // Replays also require the current authority to remain live at this boundary.
                let now = clock();
                Self::assignment_authority(state, authority, generation, now)?;
                if let Some(existing) = state.assignments.get(&assignment.id) {
                    ensure_coordination!(@convert
                        existing.worker == assignment.worker
                            && existing.generation == assignment.generation
                            && existing.ticket == assignment.ticket
                            && existing.slug == assignment.slug
                            && existing.base == assignment.base
                            && existing.return_route == assignment.return_route
                            && existing.scope == assignment.scope,
                        CoordinationError::Conflict(
                            "operation id already refers to a different assignment".into()
                        )
                    );
                    let existing = existing.clone();
                    record(self, state, &existing)?;
                    return Ok(existing);
                }
                self.assignment_focus(local_store.as_ref(), &assignment, false)?;
                Self::dispatch_rules(state, &assignment)?;
                Self::preference_rules(state, local_store.as_ref(), &assignment)?;
                ensure_coordination!(@convert
                    state
                        .workers
                        .get(&assignment.worker)
                        .is_some_and(|s| s.generation == assignment.generation && s.live(now)),
                    CoordinationError::Conflict("worker is not currently available".into())
                );
                ensure_coordination!(@convert
                    state.active_assignment(&assignment.worker).is_none(),
                    CoordinationError::Conflict("worker already has an active assignment".into())
                );
                ensure_coordination!(@convert
                    !state
                        .assignments
                        .values()
                        .any(|a| a.ticket == assignment.ticket
                            && a.phase.pending()
                            && !a.returned_for_review()),
                    CoordinationError::Conflict(
                        "ticket already assigned or awaiting integration/CI".into()
                    )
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
                ).map_err(|error| CoordinationError::Conflict(error.to_string()))?;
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

    /// Read the current shared scope at the reservation/acceptance boundary.
    /// The caller holds the selected store transaction when one exists (HS2-T5E0XX).
    fn assignment_focus(
        &self,
        store: Option<&FsStore>,
        assignment: &Assignment,
        accept_claimed: bool,
    ) -> Result<(), CoordinationError> {
        let focus = StrategyPolicy::settings_for_checkout(&self.project, &self.registry_home)?
            .milestone_focus();
        if focus.as_ref().is_ok_and(|focus| !focus.restricted()) {
            return Ok(());
        }
        let store = store
            .filter(|store| git_connection_id(store) == assignment.ticket.connection_id)
            .ok_or_else(|| {
                CoordinationError::Conflict(
                    "focused milestone membership is unsupported for this source".into(),
                )
            })?;
        let id = assignment
            .ticket
            .native_id
            .parse::<hotsheet_model::Ulid>()
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
        let ticket = store.read_ticket(&id)?;
        // Workers take an exact ticket claim before acknowledging an offer. If focus
        // changed after that admission, the same live work is already underway.
        if accept_claimed
            && ticket.claimed_by.as_deref() == Some(&assignment.worker)
            && ticket.status == hotsheet_model::Status::Started
            && !ops::claim_available(
                &ticket,
                &hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            )
        {
            return Ok(());
        }
        let focus = focus.map_err(strategy::StrategyPolicyError::from)?;
        ensure_coordination!(
            focus.admits(ticket.milestone.as_deref()),
            CoordinationError::Conflict(format!("{} is outside focused milestones", ticket.slug))
        );
        Ok(())
    }

    /// A worker's strict filters are enforced at the reservation boundary from a fresh
    /// ticket read (HS2-6WFCZR); preferences never widen what any other rule allows.
    fn preference_rules(
        state: &State,
        store: Option<&FsStore>,
        assignment: &Assignment,
    ) -> Result<(), CoordinationError> {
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
                CoordinationError::Conflict(format!(
                    "worker {} states strict ticket preferences, which cannot be checked for this ticket source",
                    assignment.worker
                ))
            })?;
        let id = assignment
            .ticket
            .native_id
            .parse::<hotsheet_model::Ulid>()
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
        let ticket = store.read_ticket(&id)?;
        if preferences.admits(&ticket) {
            Ok(())
        } else {
            Err(CoordinationError::Conflict(format!(
                "{} does not match worker {}'s strict preferences ({}); the dispatcher must not override them",
                assignment.slug,
                assignment.worker,
                preferences.strict_summary()
            )))
        }
    }

    pub fn worker_transition(
        &self,
        worker: &str,
        generation: &str,
        id: &str,
        phase: Phase,
        commit: Option<String>,
    ) -> Result<(), CoordinationError> {
        self.worker_handoff_transition(
            worker,
            generation,
            id,
            phase,
            commit.map(|commit| HandoffEvidence::Code {
                commit,
                completion_operation: None,
            }),
            false,
        )
    }

    /// A code handoff whose managed completion the worker admitted before releasing its
    /// claim (HS2-H1CBM8). The caller verifies the remote admission first. The pool
    /// carries the operation only at schema ten; the first such handoff raises an older
    /// pool once every participant runs this build, acknowledged with
    /// `all_participants_upgraded`.
    pub fn worker_admitted_handoff(
        &self,
        worker: &str,
        generation: &str,
        id: &str,
        commit: String,
        operation: hotsheet_model::Ulid,
        all_participants_upgraded: bool,
    ) -> Result<(), CoordinationError> {
        self.worker_handoff_transition(
            worker,
            generation,
            id,
            Phase::Handoff,
            Some(HandoffEvidence::Code {
                commit,
                completion_operation: Some(operation.to_string()),
            }),
            all_participants_upgraded,
        )
    }

    pub fn worker_findings_transition(
        &self,
        worker: &str,
        generation: &str,
        id: &str,
        note_id: String,
    ) -> Result<(), CoordinationError> {
        self.worker_handoff_transition(
            worker,
            generation,
            id,
            Phase::Handoff,
            Some(HandoffEvidence::Findings { note_id }),
            false,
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
    ) -> Result<(), CoordinationError> {
        if !Path::new(&path).is_absolute()
            || path.len() > 4096
            || path.chars().any(char::is_control)
        {
            return Err(CoordinationError::Conflict(
                "worktree must be a bounded absolute path".into(),
            ));
        }
        let replayed = self.change_transaction::<_, CoordinationError>(|state| {
            Ok(state.assignments.get(id).is_some_and(|a| {
                a.worker == worker && a.worktree.as_deref() == Some(path.as_str())
            }))
        })?;
        if replayed {
            return Ok(());
        }
        self.change_transaction(|state| {
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| CoordinationError::Conflict("unknown assignment".into()))?;
            if a.worker != worker || a.generation != generation {
                return Err(CoordinationError::Conflict(
                    "assignment belongs to another session".into(),
                ));
            }
            if !a.phase.pending() {
                return Err(CoordinationError::Conflict("the assignment is done".into()));
            }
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
        all_participants_upgraded: bool,
    ) -> Result<(), CoordinationError> {
        let local_store = (phase == Phase::Accepted
            && self
                .source
                .join(hotsheet_ticketing::STORE_METADATA_FILE)
                .exists())
        .then(|| FsStore::open_without_maintenance(&self.source))
        .transpose()?;
        let transition = || {
            self.change_transaction(|state| {
                let a = state
                    .assignments
                    .get_mut(id)
                    .ok_or_else(|| CoordinationError::Conflict("unknown assignment".into()))?;
                if a.worker != worker || a.generation != generation {
                    return Err(CoordinationError::Conflict(
                        "assignment belongs to another session".into(),
                    ));
                }
                if phase == a.phase && handoff == a.handoff {
                    return Ok(());
                }
                if !matches!(
                    (a.phase, phase),
                    (Phase::Offered, Phase::Accepted)
                        | (Phase::Accepted, Phase::Handoff)
                        | (Phase::Offered | Phase::Accepted, Phase::Blocked)
                ) {
                    return Err(CoordinationError::Conflict(
                        "invalid worker transition".into(),
                    ));
                }
                if phase == Phase::Accepted {
                    self.assignment_focus(local_store.as_ref(), a, true)?;
                }
                if phase == Phase::Handoff {
                    match handoff.as_ref() {
                        Some(HandoffEvidence::Code { commit, .. }) if !valid_full_sha(commit) => {
                            return Err(CoordinationError::Conflict(
                                "code handoff requires full verified commit SHA".into(),
                            ));
                        }
                        Some(HandoffEvidence::Code {
                            completion_operation: Some(operation),
                            ..
                        }) => {
                            hotsheet_model::Ulid::from_string(operation)
                                .ok()
                                .filter(|ulid| ulid.to_string() == *operation)
                                .ok_or_else(|| {
                                    CoordinationError::Conflict(
                                        "the completion operation must be an exact ULID".into(),
                                    )
                                })?;
                            if state.version < contract::COMPLETION_ADMISSION_SCHEMA {
                                ensure_coordination!(
                                    all_participants_upgraded,
                                    CoordinationError::Conflict(format!(
                                        "an admitted completion handoff needs pool schema {}; stop old participants, upgrade hotsheet-cli on every machine that uses this pool, then pass --all-participants-upgraded once",
                                        contract::COMPLETION_ADMISSION_SCHEMA
                                    ))
                                );
                                state.version = contract::COMPLETION_ADMISSION_SCHEMA;
                            }
                        }
                        Some(HandoffEvidence::Code { .. }) => {}
                        Some(HandoffEvidence::Findings { note_id }) => {
                            let _ = hotsheet_model::Ulid::from_string(note_id)
                                .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
                        }
                        None => {
                            return Err(CoordinationError::Conflict(
                                "handoff requires a code commit or findings note".into(),
                            ));
                        }
                    }
                } else if handoff.is_some() {
                    return Err(CoordinationError::Conflict(
                        "evidence is only recorded with handoff".into(),
                    ));
                }
                a.commit = match handoff.as_ref() {
                    Some(HandoffEvidence::Code { commit, .. }) => Some(commit.clone()),
                    _ => None,
                };
                a.phase = phase;
                a.handoff = handoff;
                a.record_transition(
                    phase.into(),
                    time::OffsetDateTime::now_utc(),
                    Role::Worker,
                    worker,
                )
                .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
                Ok(())
            })
        };
        match &local_store {
            Some(store) => store.with_ticket_transaction(transition),
            None => transition(),
        }
    }

    pub fn mark(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        id: &str,
        phase: Phase,
    ) -> Result<(), CoordinationError> {
        // HS2-2SJPCH: provisional work enters integration only as its rule allows. A pool
        // without a speculation ledger is not read here at all.
        if phase == Phase::Integrating {
            self.speculation_integration_rule(id)?;
        }
        self.change_batches(|state, ledger| {
            Self::integrator(state, integrator, generation, now)?;
            ensure_coordination!(
                phase != Phase::SuspendedIntegration,
                CoordinationError::Conflict(
                    "use suspend-integration with exact prerequisite and failed-gate evidence".into()
                )
            );
            if matches!(phase, Phase::Integrating | Phase::Verifying)
                && Self::active_strategy(state).rules().exclusive_integration
            {
                ensure_coordination!(
                    !state
                        .assignments
                        .values()
                        .any(|a| a.id != id
                            && matches!(a.phase, Phase::Integrating | Phase::Verifying)),
                    CoordinationError::Conflict(
                        "another ticket is integrating or verifying; serialize integrator work".into()
                    )
                );
            }
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| CoordinationError::Conflict("unknown assignment".into()))?;
            if phase == Phase::Integrating {
                ensure_coordination!(
                    matches!(a.handoff, Some(HandoffEvidence::Code { .. })),
                    CoordinationError::Conflict("only code handoffs enter integration".into())
                );
            }
            if phase == Phase::Verifying {
                ensure_coordination!(
                    matches!(a.handoff, Some(HandoffEvidence::Findings { .. })),
                    CoordinationError::Conflict("only findings handoffs enter verification".into())
                );
            }
            if phase == Phase::Ci {
                ensure_coordination!(
                    matches!(a.handoff, Some(HandoffEvidence::Code { .. })),
                    CoordinationError::Conflict("only code handoffs enter CI".into())
                );
            }
            ensure_coordination!(
                !a.returned_for_review(),
                CoordinationError::Conflict(
                    "review-returned handoff is preserved; integrate its correction assignment instead".into()
                )
            );
            // HS2-8WZ6ZS: a pr-review pull request leaves integration only through
            // pr-sync or pr-merge, which re-read the code host; a hand mark would skip the
            // approval and branch-protection check.
            if a.phase == Phase::Integrating && phase != Phase::Integrating {
                let open_pull_request = self
                    .pull_requests_locked()?
                    .and_then(|prs| prs.pull_requests.get(id).map(|record| record.state))
                    .filter(|state| *state != pull_request::PullRequestState::Merged);
                ensure_coordination!(
                    open_pull_request.is_none(),
                    CoordinationError::Conflict(format!(
                        "assignment {id} has a {} pull request; it leaves integration only through pr-sync or pr-merge",
                        open_pull_request.map(|state| state.to_string()).unwrap_or_default()
                    ))
                );
            }
            // HS2-9G0M3V: a batch member moves with its batch and completes only once the
            // batch is green, or red with a follow-up for every failure.
            Self::batch_mark_rule(ledger, id, a.phase, phase)?;
            ensure_coordination!(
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
                CoordinationError::Conflict("invalid integrator transition".into())
            );
            if a.phase != phase {
                a.phase = phase;
                a.record_transition(
                    phase.into(),
                    time::OffsetDateTime::now_utc(),
                    Role::Integrator,
                    integrator,
                ).map_err(|error| CoordinationError::Conflict(error.to_string()))?;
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
    ) -> Result<(), CoordinationError> {
        if !valid_full_sha(&evidence.main_commit) {
            return Err(CoordinationError::Conflict(
                "suspended integration requires a full main commit SHA".into(),
            ));
        }
        if evidence.prerequisite.connection_id.is_empty()
            || evidence.prerequisite.native_id.is_empty()
        {
            return Err(CoordinationError::Conflict(
                "prerequisite must be a qualified ticket reference".into(),
            ));
        }
        let _ = hotsheet_model::Ulid::from_string(&evidence.failure_note)
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
        if evidence.resumed.is_some() {
            return Err(CoordinationError::Conflict(
                "a new suspension cannot carry a prior resumption".into(),
            ));
        }
        self.change_batches(|state, ledger| {
            Self::integrator(state, integrator, generation, now)?;
            if let Some(batch) = ledger.batch_of(id) {
                return Err(CoordinationError::Conflict(format!(
                    "assignment {id} belongs to batch {}; abort the batch instead of suspending one member",
                    batch.id
                )));
            }
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| CoordinationError::Conflict("unknown assignment".into()))?;
            if a.phase == Phase::SuspendedIntegration && a.suspension.as_ref() == Some(&evidence) {
                return Ok(());
            }
            ensure_coordination!(
                a.phase == Phase::Integrating,
                CoordinationError::Conflict("only an integrating code handoff can be suspended".into())
            );
            ensure_coordination!(
                matches!(a.handoff, Some(HandoffEvidence::Code { .. })),
                CoordinationError::Conflict("suspension requires a verified code handoff".into())
            );
            ensure_coordination!(
                a.ticket != evidence.prerequisite,
                CoordinationError::Conflict("the prerequisite must be a different ticket".into())
            );
            ensure_coordination!(
                state.version >= 6 || all_participants_upgraded,
                CoordinationError::Conflict(
                    "stop old participants and switch every participant to a schema-six artifact, then pass --all-participants-upgraded".into()
                )
            );
            state.version = state.version.max(6);
            a.phase = Phase::SuspendedIntegration;
            if let Some(previous) = a.suspension.replace(evidence) {
                ensure_coordination!(
                    previous.resumed.is_some(),
                    CoordinationError::Conflict(
                        "a previous suspension must have a gate receipt before another suspension".into()
                    )
                );
                a.suspension_history.push(previous);
            }
            a.record_transition(
                TransitionKind::SuspendedIntegration,
                time::OffsetDateTime::now_utc(),
                Role::Integrator,
                integrator,
            ).map_err(|error| CoordinationError::Conflict(error.to_string()))?;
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
    ) -> Result<(), CoordinationError> {
        if !valid_full_sha(&gate.main_commit) || !valid_full_sha(&gate.tree) {
            return Err(CoordinationError::Conflict(
                "resumption requires full main commit and passed tree SHAs".into(),
            ));
        }
        let _ = hotsheet_model::Ulid::from_string(&gate.evidence_note)
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
        self.change_transaction(|state| {
            Self::integrator(state, integrator, generation, now)?;
            if Self::active_strategy(state).rules().exclusive_integration
                && state
                    .assignments
                    .values()
                    .any(|a| a.id != id && matches!(a.phase, Phase::Integrating | Phase::Verifying))
            {
                return Err(CoordinationError::Conflict(
                    "another ticket is integrating or verifying; serialize integrator work".into(),
                ));
            }
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| CoordinationError::Conflict("unknown assignment".into()))?;
            let suspension = a.suspension.as_mut().ok_or_else(|| {
                CoordinationError::Conflict(
                    "assignment has no preserved integration suspension".into(),
                )
            })?;
            if a.phase == Phase::Integrating && suspension.resumed.as_ref() == Some(&gate) {
                return Ok(());
            }
            if a.phase != Phase::SuspendedIntegration {
                return Err(CoordinationError::Conflict(
                    "only suspended integration can resume".into(),
                ));
            }
            if gate.main_commit == suspension.main_commit {
                return Err(CoordinationError::Conflict(
                    "prerequisite gate must cover a newer main commit".into(),
                ));
            }
            suspension.resumed = Some(gate);
            a.phase = Phase::Integrating;
            a.record_transition(
                TransitionKind::Integrating,
                time::OffsetDateTime::now_utc(),
                Role::Integrator,
                integrator,
            )
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
            Ok(())
        })
    }

    /// HS2-SFQ7C0: a covered external source is drained only when its own Up Next is
    /// empty and its bound backend holds no live claim, read now. Fail-closed.
    fn external_drained(
        snapshot: &Snapshot,
        probe: Option<&dyn ExternalQueueProbe>,
    ) -> Result<(), CoordinationError> {
        for id in source_support::covered_external(&snapshot.source_support) {
            let Some(probe) = probe else {
                return Err(CoordinationError::Conflict(format!(
                    "covered source '{id}' cannot be declared drained without reading its Up Next and claims"
                )));
            };
            let state = probe.read(&id).map_err(|error| {
                CoordinationError::Conflict(format!(
                    "covered source '{id}' could not confirm its Up Next and claims: {error}"
                ))
            })?;
            if !state.live_claims.is_empty() {
                return Err(CoordinationError::Conflict(format!(
                    "live ticket claims remain in flight in source '{id}'"
                )));
            }
            if !state.up_next.is_empty() {
                return Err(CoordinationError::Conflict(format!(
                    "Up Next is not drained in source '{id}'"
                )));
            }
        }
        Ok(())
    }

    pub fn finish(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        reason: &str,
    ) -> Result<(), CoordinationError> {
        self.finish_with_probe(integrator, generation, now, reason, None)
    }

    /// [`Self::finish`] that can confirm covered external sources (HS2-SFQ7C0). Without
    /// a probe, a covered external source refuses `drained`.
    pub fn finish_with_probe(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        reason: &str,
        probe: Option<&dyn ExternalQueueProbe>,
    ) -> Result<(), CoordinationError> {
        if !matches!(reason, "drained" | "blocked") {
            return Err(CoordinationError::Conflict(
                "finish reason must be drained or blocked".into(),
            ));
        }
        let snapshot = self.snapshot(now)?;
        if !snapshot.live_claims.is_empty() {
            return Err(CoordinationError::Conflict(
                "live ticket claims remain in flight, including tickets outside Up Next".into(),
            ));
        }
        if reason == "drained" && !snapshot.uncovered_sources.is_empty() {
            return Err(CoordinationError::Conflict(
                "additional enabled ticket sources are not covered by the local queue adapter"
                    .into(),
            ));
        }
        if reason == "drained" && snapshot.excluded_queue_count > 0 {
            return Err(CoordinationError::Conflict(
                "Up Next contains work outside focused milestones".into(),
            ));
        }
        if let Some(queue) = &snapshot.local_queue {
            if reason == "drained" && !queue.is_empty() {
                return Err(CoordinationError::Conflict("Up Next is not drained".into()));
            }
            if queue.iter().any(|t| {
                t.claimed_by.is_some()
                    || t.phase == Some(hotsheet_model::StartedPhase::FinalTesting)
            }) {
                return Err(CoordinationError::Conflict(
                    "ticket work or CI remains in flight".into(),
                ));
            }
        } else if reason == "drained" {
            return Err(CoordinationError::Conflict(
                "provider queue cannot be declared drained without its query/event adapter".into(),
            ));
        }
        if reason == "drained" {
            Self::external_drained(&snapshot, probe)?;
        }
        // HS2-V9BXWF: an assignment whose selected-source ticket is closed is terminal
        // for `finish`, including review-returned and findings handoffs.
        let finished: std::collections::HashSet<&str> = snapshot
            .finished_assignments
            .iter()
            .map(String::as_str)
            .collect();
        self.change_transaction(|state| {
            Self::integrator(state, integrator, generation, now)?;
            if state.assignments.values().any(|a| {
                !finished.contains(a.id.as_str())
                    && matches!(
                        a.phase,
                        Phase::Offered
                            | Phase::Accepted
                            | Phase::Handoff
                            | Phase::Verifying
                            | Phase::Integrating
                            | Phase::SuspendedIntegration
                            | Phase::Ci
                    )
            }) {
                return Err(CoordinationError::Conflict(
                    "work or CI remains in flight".into(),
                ));
            }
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
    ) -> Result<(), CoordinationError> {
        let _ = hotsheet_model::Ulid::from_string(evidence_note)
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
        self.change_transaction(|state| {
            Self::integrator(state, integrator, generation, now)?;
            let a = state
                .assignments
                .get(id)
                .ok_or_else(|| CoordinationError::Conflict("unknown assignment".into()))?;
            if !matches!(a.phase, Phase::Offered | Phase::Accepted) {
                return Err(CoordinationError::Conflict(
                    "only an interrupted worker reservation can be recovered".into(),
                ));
            }
            if state
                .workers
                .get(&a.worker)
                .is_some_and(|s| s.generation == a.generation && s.live(now))
            {
                return Err(CoordinationError::Conflict(
                    "worker availability is still live".into(),
                ));
            }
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
            )
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
            Ok(())
        })
    }

    pub fn resume(&self) -> Result<(), CoordinationError> {
        self.change_transaction(|state| {
            state.stopped = None;
            Ok(())
        })
    }

    pub fn leave(&self, role: Role, id: &str, generation: &str) -> Result<(), CoordinationError> {
        self.change_transaction(|state| {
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
