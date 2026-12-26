//! Read-only, source-scoped worker projection (HS2-DBECD0).
//! The coordination state and ticket claims remain the only authorities.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use hotsheet_jobs::watch::{Delivery, RecursiveMode, WatchStatus};
use hotsheet_model::StartedPhase;
use hotsheet_ticketing::TicketRef;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::checkout_location::{self, WorkerLocation};
use super::contract::{
    CoverageGap, HandoffEvidence, IntegrationSuspension, PlanEvent, PlannedTicket, SourceSupport,
};
use super::source_support::provider_registry_conflict;
use super::{
    Authority, CoordinationError, Coordinator, IntegrationStrategy, Phase, ReturnRoute, Role,
    Snapshot, WorkerMatch, WorkerPreferences,
};

/// A host-observed connection explicitly bound to a coordination session. The host must
/// resolve this from a registered connection/terminal id, never a process scan or name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConnectionObservation {
    pub connection_id: String,
    pub tool: String,
    pub kind: String,
    pub role: Option<String>,
    pub busy: Option<bool>,
    pub observed_alive: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Live,
    Disconnected,
    UnresolvedClaimHolder,
    UnboundConnection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerTicket {
    pub ticket: TicketRef,
    pub slug: Option<String>,
    /// A durable reservation/handoff is separate from the ticket's actual claim.
    pub assignment_id: Option<String>,
    pub assignment_phase: Option<Phase>,
    pub assignment_generation: Option<String>,
    pub handoff: Option<HandoffEvidence>,
    pub integration_suspension: Option<IntegrationSuspension>,
    pub claim_expires_at: Option<i64>,
    pub started_phase: Option<StartedPhase>,
    pub eta_at: Option<String>,
    /// The ticket is closed, but its recorded code handoff still has pending
    /// shipping or CI evidence (HS2-59B0Z3).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaiting_shipping: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerRow {
    pub id: String,
    pub role: Option<Role>,
    pub generation: Option<String>,
    pub parent: Option<String>,
    pub label: String,
    pub tool: Option<String>,
    pub connection_kind: Option<String>,
    pub connection_role: Option<String>,
    pub connection_id: Option<String>,
    pub connection_available: Option<bool>,
    pub observed_alive: Option<bool>,
    pub process_busy: Option<bool>,
    pub availability: Availability,
    pub lease_expires_at: Option<i64>,
    pub tickets: Vec<WorkerTicket>,
    pub planned: Vec<PlannedTicket>,
    /// The recorded strategy of an integrator session; None for other rows (HS2-NEY1QH).
    #[serde(default)]
    pub integration_strategy: Option<IntegrationStrategy>,
    /// A worker session's stated preferences, request and refusal; None when it states
    /// none (HS2-6WFCZR).
    #[serde(default)]
    pub preferences: Option<WorkerPreferences>,
    /// That worker's candidates, idle reason and request check (HS2-6WFCZR).
    #[serde(default)]
    pub matching: Option<WorkerMatch>,
    /// Where this session works, validated against the pool's repository (HS2-F27PB6).
    /// Absent when the session never reported a checkout or the row has no session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<WorkerLocation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerView {
    pub cursor: String,
    pub project_id: String,
    pub source_id: String,
    pub authority: Authority,
    pub workers: Vec<WorkerRow>,
    pub plan_revision: u64,
    pub plan_events: Vec<PlanEvent>,
    pub uncovered_sources: Vec<String>,
    /// `uncovered_sources`, one entry each with a name and reason (HS2-83KFB5).
    #[serde(default)]
    pub coverage_gaps: Vec<CoverageGap>,
    pub source_support: Vec<SourceSupport>,
    /// A headless read has no host connection registry to inspect.
    pub connection_coverage: bool,
    /// Expired sessions holding no non-terminal assignment, live claim or plan entry
    /// (HS2-V9BXWF). The default view omits them and reports only this count; a view
    /// built with `include_past` lists them in `workers` as well.
    #[serde(default)]
    pub past_workers: usize,
    /// The live integrator's strategy, None without a live integrator (HS2-NEY1QH).
    #[serde(default)]
    pub integration_strategy: Option<IntegrationStrategy>,
    /// Durable Steady Main goal and staged transition facts (HS2-0BJ1A3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cadence: Option<super::batch_staged::CadenceStatus>,
    /// The release train: open departure, next departure and pending contents (HS2-RCKZSE).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub train: Option<super::release_train::TrainStatus>,
    /// The checkout's effective shared work focus and this source's excluded Up Next work
    /// (HS2-6HP49D). The authoritative snapshot cursor includes both (HS2-T5E0XX).
    #[serde(default)]
    pub focused_milestones: Vec<String>,
    #[serde(default)]
    pub excluded_queue_count: usize,
    /// Ready tickets no live idle worker's strict preferences admit (HS2-6WFCZR).
    #[serde(default)]
    pub unmatched_tickets: Vec<String>,
    /// Starvation episodes which have reached the fairness delay (HS2-JXQJKR).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starving_tickets: Vec<super::starvation::StarvingTicket>,
    /// Provisional assignments with their speculative base and pending gates
    /// (HS2-2SJPCH). Absent when the pool never reserved provisional work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speculation: Option<super::speculation::SpeculationStatus>,
    /// Batch integration state for the integrator card (HS2-S76HW1). Absent until a batch
    /// was ever opened, like `coordination status`'s `batches`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batches: Option<WorkerBatches>,
}

/// The batch facts a worker view shows: the effective strategy, a tripped circuit breaker,
/// and every unfinished batch (HS2-S76HW1). Ledger internals such as member paths and
/// completion receipts stay in `coordination batch-status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerBatches {
    /// `serial` while the circuit breaker is tripped, else the integrator's strategy.
    pub effective_strategy: IntegrationStrategy,
    /// Present while the circuit breaker is tripped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaker_tripped: Option<WorkerBreakerTrip>,
    /// Batches whose tickets are not all done, oldest first.
    pub active: Vec<WorkerBatch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerBreakerTrip {
    /// Unix seconds.
    pub at: i64,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerBatch {
    pub id: String,
    pub state: super::batch::BatchState,
    /// Unix seconds.
    pub opened_at: i64,
    pub members: Vec<WorkerBatchMember>,
    /// The covering CI run once the batch was pushed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// Follow-up bug slugs attributed to a red batch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abort_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerBatchMember {
    pub ticket: TicketRef,
    pub slug: String,
}

impl WorkerBatches {
    /// Project `coordination status`'s batch facts; None when no batch was ever opened.
    pub fn from_status(status: Option<&super::batch::BatchStatus>) -> Option<Self> {
        let status = status?;
        let mut active: Vec<WorkerBatch> = status
            .active
            .iter()
            .map(|batch| WorkerBatch {
                id: batch.id.clone(),
                state: batch.state,
                opened_at: batch.opened_at,
                members: batch
                    .tickets
                    .iter()
                    .map(|member| WorkerBatchMember {
                        ticket: member.ticket.clone(),
                        slug: member.slug.clone(),
                    })
                    .collect(),
                run: batch.run.clone(),
                follow_ups: batch
                    .failures
                    .iter()
                    .map(|failure| failure.follow_up.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                abort_reason: batch.abort_reason.clone(),
            })
            .collect();
        active.sort_by(|a, b| a.opened_at.cmp(&b.opened_at).then_with(|| a.id.cmp(&b.id)));
        Some(Self {
            effective_strategy: status.effective_strategy,
            breaker_tripped: status
                .breaker
                .tripped
                .as_ref()
                .map(|trip| WorkerBreakerTrip {
                    at: trip.at,
                    reason: trip.reason.clone(),
                }),
            active,
        })
    }
}

impl WorkerView {
    /// Attach each session's validated location (HS2-F27PB6). `common_dir` is the pool's Git
    /// common directory ([`Coordinator::git_common_dir`]); an unvalidated report reads
    /// `unknown` and its path is dropped. Plain file reads only; the cursor is unchanged.
    pub fn locate(&mut self, snapshot: &Snapshot, common_dir: &std::path::Path) {
        let state = &snapshot.state;
        let reported: BTreeMap<&str, &str> = state
            .integrator
            .iter()
            .chain(state.dispatcher.iter())
            .chain(state.workers.values())
            .filter_map(|session| Some((session.id.as_str(), session.checkout.as_deref()?)))
            .collect();
        for row in &mut self.workers {
            row.location = row
                .role
                .and_then(|_| reported.get(row.id.as_str()))
                .map(|root| checkout_location::resolve(common_dir, root).0);
        }
    }

    /// The first component is the authoritative coordination cursor. The second
    /// covers only explicitly observed host connections.
    pub fn coordination_cursor(after: &str) -> &str {
        after.split_once('.').map_or(after, |(cursor, _)| cursor)
    }

    /// The shared status cursor intentionally normalizes live lease deadlines.
    /// Worker consumers display exact deadlines, so renewals need their own cursor.
    pub fn worker_state_cursor(snapshot: &Snapshot) -> String {
        format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&(
                    &snapshot.cursor,
                    &snapshot.state.integrator,
                    &snapshot.state.dispatcher,
                    &snapshot.state.workers,
                ))
                .expect("worker state serializes")
            )
        )
    }

    /// Compose one worker per exact coordination identity, including disconnected
    /// sessions with retained assignments and claim holders without a session.
    /// Past workers are omitted (HS2-V9BXWF); see [`Self::from_snapshot_including_past`].
    pub fn from_snapshot(
        snapshot: &Snapshot,
        now: i64,
        connections: &BTreeMap<String, ConnectionObservation>,
        connection_coverage: bool,
    ) -> Self {
        Self::project(snapshot, now, connections, connection_coverage, false)
    }

    /// The same projection, also listing expired sessions that hold nothing (HS2-V9BXWF).
    pub fn from_snapshot_including_past(
        snapshot: &Snapshot,
        now: i64,
        connections: &BTreeMap<String, ConnectionObservation>,
        connection_coverage: bool,
    ) -> Self {
        Self::project(snapshot, now, connections, connection_coverage, true)
    }

    fn project(
        snapshot: &Snapshot,
        now: i64,
        connections: &BTreeMap<String, ConnectionObservation>,
        connection_coverage: bool,
        include_past: bool,
    ) -> Self {
        let state = &snapshot.state;
        // A closed ticket stays visible only while its exact code handoff still
        // needs shipping or a standing gate (HS2-59B0Z3).
        let finished: BTreeSet<&str> = snapshot
            .finished_assignments
            .iter()
            .map(String::as_str)
            .collect();
        let awaiting_shipping: BTreeSet<&str> = snapshot
            .pending_worker_shipping
            .iter()
            .map(String::as_str)
            .collect();
        let mut rows = BTreeMap::<String, WorkerRow>::new();
        for (role, session) in state
            .integrator
            .iter()
            .map(|s| (Role::Integrator, s))
            .chain(state.dispatcher.iter().map(|s| (Role::Dispatcher, s)))
            .chain(state.workers.values().map(|s| (Role::Worker, s)))
        {
            let connection_id = match &session.return_route {
                ReturnRoute::Terminal(id) => Some(id.clone()),
                _ => None,
            };
            let observed = connection_id.as_ref().and_then(|id| connections.get(id));
            let parent = match &session.return_route {
                ReturnRoute::NativeParent(id) => Some(id.clone()),
                _ => None,
            };
            rows.insert(
                session.id.clone(),
                WorkerRow {
                    id: session.id.clone(),
                    role: Some(role),
                    generation: Some(session.generation.clone()),
                    parent,
                    label: session.id.clone(),
                    tool: observed.map(|c| c.tool.clone()),
                    connection_kind: observed.map(|c| c.kind.clone()),
                    connection_role: observed.and_then(|c| c.role.clone()),
                    connection_id: connection_id.clone(),
                    connection_available: connection_id
                        .as_ref()
                        .and_then(|_| connection_coverage.then_some(observed.is_some())),
                    process_busy: observed.and_then(|c| c.busy),
                    observed_alive: observed.and_then(|c| c.observed_alive),
                    availability: if session.expires_at > now {
                        Availability::Live
                    } else {
                        Availability::Disconnected
                    },
                    lease_expires_at: Some(session.expires_at),
                    tickets: Vec::new(),
                    planned: Vec::new(),
                    integration_strategy: (role == Role::Integrator).then_some(session.strategy),
                    preferences: (!session.preferences.is_empty())
                        .then(|| session.preferences.clone()),
                    matching: snapshot.worker_matches.get(&session.id).cloned(),
                    location: None,
                },
            );
        }
        let queue: BTreeMap<String, _> = snapshot
            .local_queue
            .iter()
            .flatten()
            .map(|entry| (entry.ticket.qualified(), entry))
            .collect();
        let mut tickets = BTreeMap::<String, Vec<WorkerTicket>>::new();
        for assignment in state.assignments.values().filter(|a| {
            awaiting_shipping.contains(a.id.as_str())
                || (a.phase.pending() && !finished.contains(a.id.as_str()))
        }) {
            let key = assignment.ticket.qualified();
            let detail = queue.get(&key);
            tickets
                .entry(assignment.worker.clone())
                .or_default()
                .push(WorkerTicket {
                    ticket: assignment.ticket.clone(),
                    slug: Some(assignment.slug.clone()),
                    assignment_id: Some(assignment.id.clone()),
                    assignment_phase: Some(assignment.phase),
                    assignment_generation: Some(assignment.generation.clone()),
                    handoff: assignment.handoff.clone().or_else(|| {
                        assignment
                            .commit
                            .as_ref()
                            .map(|commit| HandoffEvidence::Code {
                                commit: commit.clone(),
                                completion_operation: None,
                            })
                    }),
                    integration_suspension: assignment.suspension.clone(),
                    claim_expires_at: None,
                    started_phase: detail.and_then(|d| d.phase),
                    eta_at: None,
                    awaiting_shipping: awaiting_shipping.contains(assignment.id.as_str()),
                });
        }
        for claim in &snapshot.live_claims {
            let key = claim.ticket.qualified();
            let detail = queue.get(&key);
            tickets
                .entry(claim.worker.clone())
                .or_default()
                .push(WorkerTicket {
                    ticket: claim.ticket.clone(),
                    slug: detail.map(|d| d.slug.clone()),
                    assignment_id: None,
                    assignment_phase: None,
                    assignment_generation: None,
                    handoff: None,
                    integration_suspension: None,
                    claim_expires_at: Some(claim.expires_at),
                    started_phase: claim.started_phase.or_else(|| detail.and_then(|d| d.phase)),
                    eta_at: claim.eta_at.clone(),
                    awaiting_shipping: false,
                });
        }
        for (worker, mut held) in tickets {
            let row = rows.entry(worker.clone()).or_insert_with(|| WorkerRow {
                id: worker.clone(),
                role: None,
                generation: None,
                parent: None,
                label: worker,
                tool: None,
                connection_kind: None,
                connection_role: None,
                connection_id: None,
                connection_available: None,
                observed_alive: None,
                process_busy: None,
                // HS2-ESFNC1: a holder the pool no longer registers (such as a worker that
                // left after its handoff) is disconnected; only a live claim it still
                // holds makes it an unresolved claim holder. Only live-claim rows carry
                // `claim_expires_at`.
                availability: if held.iter().any(|ticket| ticket.claim_expires_at.is_some()) {
                    Availability::UnresolvedClaimHolder
                } else {
                    Availability::Disconnected
                },
                lease_expires_at: None,
                tickets: Vec::new(),
                planned: Vec::new(),
                integration_strategy: None,
                preferences: None,
                matching: None,
                location: None,
            });
            held.sort_by_key(|ticket| (ticket.ticket.qualified(), ticket.assignment_id.clone()));
            row.tickets = held;
        }
        // A host-registered external session can exist before a coordination session.
        // Only its explicit connection identity is known; keep its role/worker id
        // unresolved and suppress it when a session binds that same terminal id.
        let bound: BTreeSet<_> = rows
            .values()
            .filter_map(|row| row.connection_id.clone())
            .collect();
        for connection in connections
            .values()
            .filter(|c| !bound.contains(&c.connection_id))
        {
            let id = format!("connection:{}", connection.connection_id);
            rows.insert(
                id.clone(),
                WorkerRow {
                    id,
                    role: None,
                    generation: None,
                    parent: None,
                    label: connection.tool.clone(),
                    tool: Some(connection.tool.clone()),
                    connection_kind: Some(connection.kind.clone()),
                    connection_role: connection.role.clone(),
                    connection_id: Some(connection.connection_id.clone()),
                    connection_available: Some(true),
                    observed_alive: connection.observed_alive,
                    process_busy: connection.busy,
                    availability: Availability::UnboundConnection,
                    lease_expires_at: None,
                    tickets: Vec::new(),
                    planned: Vec::new(),
                    integration_strategy: None,
                    preferences: None,
                    matching: None,
                    location: None,
                },
            );
        }
        for planned in &snapshot.planned {
            let row = rows
                .entry(planned.entry.worker.clone())
                .or_insert_with(|| WorkerRow {
                    id: planned.entry.worker.clone(),
                    role: None,
                    generation: None,
                    parent: None,
                    label: planned.entry.worker.clone(),
                    tool: None,
                    connection_kind: None,
                    connection_role: None,
                    connection_id: None,
                    connection_available: None,
                    observed_alive: None,
                    process_busy: None,
                    availability: Availability::Disconnected,
                    lease_expires_at: None,
                    tickets: Vec::new(),
                    planned: Vec::new(),
                    integration_strategy: None,
                    preferences: None,
                    matching: None,
                    location: None,
                });
            row.planned.push(planned.clone());
        }
        // HS2-V9BXWF: an expired session that holds nothing and has no observed live
        // connection is a past worker, hidden from the default view.
        let (past, current): (Vec<_>, Vec<_>) = rows.into_values().partition(|row| {
            row.role.is_some()
                && row.availability == Availability::Disconnected
                && row.connection_available != Some(true)
                && row.tickets.is_empty()
                && row.planned.is_empty()
        });
        let past_workers = past.len();
        let mut workers = current;
        if include_past {
            workers.extend(past);
        }
        // Explicit role order is an interaction contract; stable ids break ties.
        workers.sort_by_key(|row| {
            let order = match row.role {
                Some(Role::Integrator) => 0,
                Some(Role::Dispatcher) => 1,
                Some(Role::Worker) => 2,
                None => 3,
            };
            (
                order,
                row.parent.clone().unwrap_or_default(),
                row.id.clone(),
            )
        });
        // The snapshot names unsupported/unknown sources; never infer an empty source
        // from its absence in local_queue.
        let uncovered_sources: Vec<_> = snapshot
            .uncovered_sources
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let observation_hash = Sha256::digest(
            serde_json::to_vec(&(connections, connection_coverage))
                .expect("connection observations serialize"),
        );
        Self {
            cursor: format!(
                "{}.{:x}",
                Self::worker_state_cursor(snapshot),
                observation_hash
            ),
            project_id: state.project_id.clone(),
            source_id: state.source_id.clone(),
            authority: state.authority,
            workers,
            plan_revision: state.plan_revision,
            plan_events: state.plan_events.clone(),
            uncovered_sources,
            coverage_gaps: snapshot.coverage_gaps.clone(),
            source_support: snapshot.source_support.clone(),
            connection_coverage,
            past_workers,
            integration_strategy: snapshot.integration_strategy,
            cadence: snapshot
                .batches
                .as_ref()
                .and_then(|batches| batches.cadence.clone()),
            train: snapshot
                .batches
                .as_ref()
                .and_then(|batches| batches.train.clone()),
            focused_milestones: snapshot.focused_milestones.clone(),
            excluded_queue_count: snapshot.excluded_queue_count,
            unmatched_tickets: snapshot.unmatched_tickets.clone(),
            starving_tickets: snapshot.starving_tickets.clone(),
            speculation: snapshot.speculation.clone(),
            batches: WorkerBatches::from_status(snapshot.batches.as_ref()),
        }
    }
}

/// What wakes a worker-snapshot wait: a file event, or the stream's own status.
enum Wake {
    Event(Delivery),
    Status(WatchStatus),
}

/// Delay to the whole-second boundary at which the snapshot treats a lease as expired.
fn expiry_delay(expiry: i64, now: time::OffsetDateTime) -> Duration {
    let seconds = u64::try_from(expiry.saturating_sub(now.unix_timestamp())).unwrap_or_default();
    Duration::from_secs(seconds).saturating_sub(Duration::from_nanos(u64::from(now.nanosecond())))
}

/// Observable progress of one worker-snapshot wait (HS2-QVWZDP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchStep {
    /// The watcher is registered and the initial cursor still matches.
    Armed,
    /// A cancellation-check slice elapsed without reading the source.
    IdleSlice,
    /// A relevant filesystem event or lease/deadline expiry re-read the source.
    Rescanned,
    /// HS2-JE63XJ: the file-event stream went live (or its start was refused and is
    /// retried), so the source was read once to cover what changed before events could
    /// be trusted. Not an idle check, and not a change.
    StreamStatus(WatchStatus),
    /// The cancel flag ended the wait; the watcher drops on return.
    Cancelled,
}

impl Coordinator {
    /// Long-poll the authoritative coordination snapshot without registering or
    /// renewing a session. Subscribing before the first read closes the race with
    /// concurrent state and ticket writes (HS2-DBECD0).
    pub fn watch_worker_snapshot(
        &self,
        after: &str,
        max_wait: Duration,
    ) -> Result<Snapshot, CoordinationError> {
        self.watch_worker_snapshot_with_cancel(after, max_wait, None)
    }

    /// A server request can cancel its filesystem watcher on disconnect or an
    /// independent connection event; idle checks never rescan the source.
    pub fn watch_worker_snapshot_with_cancel(
        &self,
        after: &str,
        max_wait: Duration,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Snapshot, CoordinationError> {
        self.watch_worker_snapshot_observed(
            after,
            max_wait,
            cancelled,
            time::OffsetDateTime::now_utc,
            &mut |_| {},
        )
    }

    /// The wait loop, reporting each [`WatchStep`] so tests can synchronize on
    /// the watcher's real progress instead of wall time (HS2-QVWZDP).
    fn watch_worker_snapshot_observed(
        &self,
        after: &str,
        max_wait: Duration,
        cancelled: Option<&AtomicBool>,
        clock: impl Fn() -> time::OffsetDateTime,
        observe: &mut dyn FnMut(WatchStep),
    ) -> Result<Snapshot, CoordinationError> {
        let (sender, receiver) = mpsc::channel();
        std::fs::create_dir_all(&self.registry_home)?;
        // HS2-7QPJ05: platform events name canonical paths (`/private/var` on macOS), and
        // the provider registry now lives directly in the home, so compare against it.
        let registry_home = hotsheet_sync::paths::canonicalize(&self.registry_home)
            .unwrap_or_else(|_| self.registry_home.clone());
        let settings_directory = self.project.join(".hotsheet2");
        let mut settings_directory_watched = settings_directory.is_dir();
        // HS2-7QPJ05: provider configuration is the machine's one registry in the home.
        let providers =
            hotsheet_ticketing::ProviderConfigRegistry::for_store_in(&registry_home, &self.source)
                .map_err(provider_registry_conflict)?
                .path()
                .to_path_buf();
        let providers_directory = providers
            .parent()
            .map_or_else(|| registry_home.clone(), std::path::Path::to_path_buf);
        let git_common = self
            .directory
            .parent()
            .expect("coordination has a Git common directory");
        let packed_refs = git_common.join("packed-refs");
        let mut shipping_directories = ["refs", "reftable", "hotsheet-integrations"].map(|name| {
            let path = git_common.join(name);
            let watched = path.is_dir();
            (path, watched)
        });
        // Every path is registered before the platform watcher starts once
        // (HS2-N1QDZW). HS2-F6F42W: it starts on its own thread, so the first read below
        // happens at once; going live, or a refused start while it is retried, is a
        // rescan that reads again.
        let status = sender.clone();
        let written = sender.clone();
        // HS2-JE63XJ: the stream's own status is told apart from its events, so the read
        // it calls for is reported as such, never as a change.
        // HS2-HQJTR6: live only once the stream delivers a probe written into the
        // coordination directory, so a lagging stream keeps the re-check reading.
        let mut watched = vec![
            (self.directory.as_path(), RecursiveMode::NonRecursive),
            (self.source.as_path(), RecursiveMode::Recursive),
            (registry_home.as_path(), RecursiveMode::NonRecursive),
            (providers_directory.as_path(), RecursiveMode::NonRecursive),
            (git_common, RecursiveMode::NonRecursive),
        ];
        super::wait::add_settings_watches(
            &mut watched,
            &self.project,
            &settings_directory,
            settings_directory_watched,
        );
        watched.extend(
            shipping_directories
                .iter()
                .filter(|(_, exists)| *exists)
                .map(|(path, _)| (path.as_path(), RecursiveMode::Recursive)),
        );
        let watcher = self.proven_watcher(
            &watched,
            move |event: Delivery| {
                let _ = sender.send(Wake::Event(event)); // the receiver may be gone; nothing to tell
            },
            move |state| {
                let _ = status.send(Wake::Status(state)); // the receiver may be gone; nothing to tell
            },
        );
        // HS2-6YGPF9: pool writers also wake this view directly, so a stream that falls
        // behind after it was proven cannot hold a coordination change back.
        let _producer = self.producer_wake(move |event| {
            let _ = written.send(Wake::Event(event)); // the receiver may be gone; nothing to tell
        });
        let mut sampled_at = clock().unix_timestamp();
        let mut snapshot = self.snapshot(sampled_at)?;
        if WorkerView::worker_state_cursor(&snapshot) != after || max_wait.is_zero() {
            return Ok(snapshot);
        }
        let deadline = Instant::now() + max_wait;
        observe(WatchStep::Armed);
        loop {
            if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                observe(WatchStep::Cancelled);
                return Ok(snapshot);
            }
            let now = clock();
            let next_expiry = snapshot
                .state
                .integrator
                .iter()
                .chain(snapshot.state.dispatcher.iter())
                .chain(snapshot.state.workers.values())
                .map(|session| session.expires_at)
                .chain(snapshot.live_claims.iter().map(|claim| claim.expires_at))
                .chain(snapshot.starvation_deadline)
                // HS2-X02H47: a cancellation slice can cross an expiry before the next
                // iteration. Only a snapshot read has incorporated that transition.
                .filter(|at| *at > sampled_at)
                .min();
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(snapshot);
            }
            let wait = next_expiry.map_or(remaining, |at| remaining.min(expiry_delay(at, now)));
            let slice = if cancelled.is_some() {
                wait.min(Duration::from_millis(250))
            } else {
                wait
            };
            // HS2-F6F42W: until the stream is live nothing reports a change, so read again
            // at the re-check interval (local files only).
            let pending = watcher.recheck().filter(|pending| *pending < slice);
            let slice = pending.unwrap_or(slice);
            // An already-due lease takes priority over unrelated queued events.
            let wake = if wait.is_zero() {
                Err(mpsc::RecvTimeoutError::Timeout)
            } else {
                receiver.recv_timeout(slice)
            };
            // The step a read is reported as, when this wake calls for one.
            let mut settings_replaced = false;
            let read = match wake {
                Ok(Wake::Status(state)) => Some(WatchStep::StreamStatus(state)),
                Ok(Wake::Event(Ok(event))) => {
                    settings_replaced =
                        super::wait::settings_directory_replaced(&event, &settings_directory);
                    let tickets = self.source.join("tickets");
                    let checkouts = registry_home.join("checkouts.json");
                    let state = self.directory.join("state.json");
                    let settings = settings_directory.join("settings.json");
                    let relevant = event.need_rescan()
                        || event.paths.iter().any(|path| {
                            path == &state
                                || path == &self.directory.join(super::starvation::LEDGER_FILE)
                                || path == &settings
                                || path == &settings_directory
                                || path == &providers
                                || path == &checkouts
                                || path == &packed_refs
                                || path.starts_with(&tickets)
                                || shipping_directories
                                    .iter()
                                    .any(|(directory, _)| path.starts_with(directory))
                        });
                    relevant.then_some(WatchStep::Rescanned)
                }
                Err(mpsc::RecvTimeoutError::Timeout) if pending.is_some() => {
                    Some(WatchStep::Rescanned)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let expired = slice == wait;
                    if !expired {
                        observe(WatchStep::IdleSlice);
                    }
                    expired.then_some(WatchStep::Rescanned)
                }
                Ok(Wake::Event(Err(error))) => {
                    return Err(CoordinationError::Storage(format!(
                        "worker view watch failed: {error}"
                    )));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(CoordinationError::Storage(
                        "worker view watch disconnected; reconnect from cursor".into(),
                    ));
                }
            };
            if let Some(step) = read {
                super::wait::reconcile_settings_watch(
                    &watcher,
                    &settings_directory,
                    &mut settings_directory_watched,
                    settings_replaced,
                );
                for (directory, watched) in &mut shipping_directories {
                    if !*watched && directory.is_dir() {
                        watcher.add(directory, RecursiveMode::Recursive);
                        *watched = true;
                    }
                }
                sampled_at = clock().unix_timestamp();
                snapshot = self.snapshot(sampled_at)?;
                // HS2-W34CV2, HS2-N00S78: report a completed read, so a later
                // write cannot masquerade as a wake by racing this snapshot.
                observe(step);
                if WorkerView::worker_state_cursor(&snapshot) != after {
                    return Ok(snapshot);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::contract::{Assignment, LiveClaim, State};
    use crate::coordination::{ReturnRoute, Session, Snapshot};

    fn ticket(native_id: &str) -> TicketRef {
        TicketRef {
            connection_id: "source-a".into(),
            native_id: native_id.into(),
        }
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            cursor: "cursor-a".into(),
            state: State::new("project-a".into(), "source-a".into()),
            live_workers: Vec::new(),
            live_integrator: false,
            live_dispatcher: false,
            dispatch_blockers: Vec::new(),
            local_queue: Some(Vec::new()),
            focused_milestones: Vec::new(),
            excluded_queue_count: 0,
            queue_support: "selected_local_source_only".into(),
            uncovered_sources: vec!["external-b".into()],
            coverage_gaps: Vec::new(),
            live_claims: Vec::new(),
            source_support: Vec::new(),
            planned: Vec::new(),
            finished_assignments: Vec::new(),
            pending_worker_shipping: Vec::new(),
            integration_strategy: None,
            worker_matches: Default::default(),
            unmatched_tickets: Vec::new(),
            starving_tickets: Vec::new(),
            starvation_deadline: None,
            starvation_delay_seconds: 1800,
            batches: None,
            speculation: None,
            pull_requests: None,
        }
    }

    #[test]
    fn hs2_6hp49d_worker_view_projects_authoritative_work_focus() {
        let mut snapshot = snapshot();
        let unrestricted = WorkerView::from_snapshot(&snapshot, 20, &BTreeMap::new(), true);
        assert!(unrestricted.focused_milestones.is_empty());
        assert_eq!(unrestricted.excluded_queue_count, 0);
        snapshot.focused_milestones = vec!["0123456789".into(), "ABCDEFGHJK".into()];
        snapshot.excluded_queue_count = 3;
        snapshot.cursor = "focus-changed".into();
        let focused = WorkerView::from_snapshot(&snapshot, 20, &BTreeMap::new(), true);
        assert_eq!(focused.focused_milestones, snapshot.focused_milestones);
        assert_eq!(focused.excluded_queue_count, 3);
        assert_ne!(focused.cursor, unrestricted.cursor);
        let encoded = serde_json::to_value(focused).unwrap();
        assert_eq!(
            encoded["focused_milestones"],
            serde_json::json!(snapshot.focused_milestones)
        );
        assert_eq!(encoded["excluded_queue_count"], 3);
    }

    fn session(id: &str, generation: &str, expires_at: i64, route: ReturnRoute) -> Session {
        Session {
            id: id.into(),
            generation: generation.into(),
            expires_at,
            return_route: route,
            strategy: Default::default(),
            preferences: Default::default(),
            checkout: None,
        }
    }

    fn assignment(worker: &str, generation: &str, id: &str, phase: Phase) -> Assignment {
        Assignment {
            id: format!("operation-{id}"),
            worker: worker.into(),
            generation: generation.into(),
            ticket: ticket(id),
            slug: format!("HS2-{id}"),
            base: "0".repeat(40),
            phase,
            commit: None,
            handoff: None,
            return_route: ReturnRoute::HumanRelay,
            recovery_note: None,
            suspension: None,
            suspension_history: Vec::new(),
            scope: Vec::new(),
            transitions: Vec::new(),
            retirement_note: None,
            worktree: None,
        }
    }

    fn batch_manifest(
        id: &str,
        state: &str,
        opened_at: i64,
        extra: serde_json::Value,
    ) -> serde_json::Value {
        let mut manifest = serde_json::json!({
            "id": id,
            "integrator": "integrator-1",
            "generation": "g1",
            "state": state,
            "opened_at": opened_at,
            "tickets": [
                {"assignment": "a1", "ticket": {"connection_id": "source-a", "native_id": "1"}, "slug": "HS-1", "source_commit": "c1", "paths": ["src/a.rs"]},
                {"assignment": "a2", "ticket": {"connection_id": "source-a", "native_id": "2"}, "slug": "HS-2", "source_commit": "c2", "paths": ["src/b.rs"]},
            ],
        });
        manifest
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        manifest
    }

    #[test]
    fn hs2_s76hw1_projects_batch_state_without_ledger_internals() {
        // No batch was ever opened: the view carries no batch section at all.
        let view = WorkerView::from_snapshot(&snapshot(), 0, &BTreeMap::new(), false);
        assert_eq!(view.batches, None);
        assert!(
            serde_json::to_value(&view)
                .unwrap()
                .get("batches")
                .is_none()
        );

        let status: super::super::batch::BatchStatus = serde_json::from_value(serde_json::json!({
            "effective_strategy": "serial",
            "breaker": {
                "consecutive_red": 2,
                "red_since": 100,
                "tripped": {"at": 200, "reason": "2 consecutive red batches"},
            },
            "active": [
                batch_manifest("b2", "red", 50, serde_json::json!({
                    "run": "run-9",
                    "failures": [
                        {"key": "k1", "follow_up": "HS-9", "suspects": ["HS-1"]},
                        {"key": "k2", "follow_up": "HS-9"},
                        {"key": "k3", "follow_up": "HS-8"},
                    ],
                })),
                batch_manifest("b1", "integrating", 10, serde_json::json!({})),
            ],
        }))
        .unwrap();
        let mut with_batches = snapshot();
        with_batches.batches = Some(status);
        let view = WorkerView::from_snapshot(&with_batches, 0, &BTreeMap::new(), false);
        let batches = view.batches.expect("batch section");
        assert_eq!(batches.effective_strategy, IntegrationStrategy::Serial);
        assert_eq!(
            batches.breaker_tripped,
            Some(WorkerBreakerTrip {
                at: 200,
                reason: "2 consecutive red batches".into()
            })
        );
        // Oldest first; follow-ups deduplicated and sorted; members keep their qualified refs.
        assert_eq!(
            batches
                .active
                .iter()
                .map(|b| b.id.as_str())
                .collect::<Vec<_>>(),
            ["b1", "b2"]
        );
        let red = &batches.active[1];
        assert_eq!(red.state, super::super::batch::BatchState::Red);
        assert_eq!(red.run.as_deref(), Some("run-9"));
        assert_eq!(red.follow_ups, ["HS-8", "HS-9"]);
        assert_eq!(
            red.members,
            [
                WorkerBatchMember {
                    ticket: ticket("1"),
                    slug: "HS-1".into()
                },
                WorkerBatchMember {
                    ticket: ticket("2"),
                    slug: "HS-2".into()
                },
            ]
        );
        // Ledger internals (paths, source commits) never reach the worker view.
        let json = serde_json::to_string(&batches.active).unwrap();
        assert!(!json.contains("src/a.rs") && !json.contains("source_commit"));
        // A breaker that is not tripped serializes no trip.
        let mut quiet = with_batches.batches.clone().unwrap();
        quiet.breaker.tripped = None;
        quiet.effective_strategy = IntegrationStrategy::Batch;
        let projected = WorkerBatches::from_status(Some(&quiet)).unwrap();
        assert_eq!(projected.breaker_tripped, None);
        assert!(
            serde_json::to_value(&projected)
                .unwrap()
                .get("breaker_tripped")
                .is_none()
        );
    }

    #[test]
    fn hs2_59b0z3_keeps_closed_unshipped_work_without_reintroducing_stopped_idle_workers() {
        let mut snapshot = snapshot();
        snapshot.state.workers.insert(
            "live".into(),
            session("live", "g1", 300, ReturnRoute::HumanRelay),
        );
        snapshot.state.workers.insert(
            "recently-stopped".into(),
            session("recently-stopped", "g1", 249, ReturnRoute::HumanRelay),
        );
        let completed = assignment("integrated", "g1", "closed", Phase::Done);
        snapshot
            .state
            .assignments
            .insert(completed.id.clone(), completed);
        let parked = assignment("disconnected", "g1", "parked", Phase::Done);
        snapshot.pending_worker_shipping.push(parked.id.clone());
        snapshot.state.assignments.insert(parked.id.clone(), parked);
        let stalled = assignment("ci-worker", "g1", "ci", Phase::Ci);
        snapshot.finished_assignments.push(stalled.id.clone());
        snapshot.pending_worker_shipping.push(stalled.id.clone());
        snapshot
            .state
            .assignments
            .insert(stalled.id.clone(), stalled);

        let visible = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), false);
        assert_eq!(
            visible
                .workers
                .iter()
                .map(|worker| worker.id.as_str())
                .collect::<Vec<_>>(),
            ["live", "ci-worker", "disconnected"]
        );
        assert_eq!(visible.workers[2].availability, Availability::Disconnected);
        assert_eq!(
            visible.workers[1].tickets[0].assignment_phase,
            Some(Phase::Ci)
        );
        assert!(visible.workers[1].tickets[0].awaiting_shipping);
        assert!(visible.workers[2].tickets[0].awaiting_shipping);
        assert_eq!(visible.past_workers, 1);

        snapshot
            .pending_worker_shipping
            .retain(|id| id != "operation-parked");
        snapshot.state.workers.insert(
            "disconnected".into(),
            session("disconnected", "g2", 300, ReturnRoute::HumanRelay),
        );
        let reconnected = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), false);
        let resumed = reconnected
            .workers
            .iter()
            .find(|worker| worker.id == "disconnected")
            .unwrap();
        assert_eq!(resumed.availability, Availability::Live);
        assert!(resumed.tickets.is_empty());
        let history =
            WorkerView::from_snapshot_including_past(&snapshot, 250, &BTreeMap::new(), false);
        assert!(
            history
                .workers
                .iter()
                .any(|worker| worker.id == "recently-stopped")
        );
    }

    #[test]
    fn hs2_dbecd0_distinguishes_live_claim_handoff_and_disconnected_work() {
        let mut snapshot = snapshot();
        snapshot.state.integrator =
            Some(session("integrator", "gen-1", 300, ReturnRoute::HumanRelay));
        snapshot.state.workers.insert(
            "worker-a".into(),
            session(
                "worker-a",
                "gen-2",
                200,
                ReturnRoute::NativeParent("integrator".into()),
            ),
        );
        snapshot.state.assignments.insert(
            "offered".into(),
            assignment("worker-a", "gen-2", "A", Phase::Offered),
        );
        let mut handoff = assignment("worker-a", "gen-2", "B", Phase::Ci);
        handoff.handoff = Some(HandoffEvidence::Code {
            commit: "a".repeat(40),
            completion_operation: None,
        });
        handoff.suspension = Some(IntegrationSuspension {
            main_commit: "b".repeat(40),
            prerequisite: ticket("P"),
            failure_note: "note-p".into(),
            resumed: None,
        });
        snapshot.state.assignments.insert("handoff".into(), handoff);
        snapshot.live_claims.push(LiveClaim {
            ticket: ticket("A"),
            worker: "worker-a".into(),
            expires_at: 260,
            started_phase: None,
            eta_at: Some("2026-10-30T00:00:00Z".into()),
        });
        snapshot.live_claims.push(LiveClaim {
            ticket: ticket("C"),
            worker: "unknown-holder".into(),
            expires_at: 260,
            started_phase: None,
            eta_at: None,
        });
        let view = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), false);
        assert_eq!(view.workers.len(), 3);
        assert_eq!(view.workers[0].id, "integrator");
        let worker = &view.workers[1];
        assert_eq!(worker.availability, Availability::Disconnected);
        assert_eq!(worker.parent.as_deref(), Some("integrator"));
        assert_eq!(
            worker.tickets.len(),
            3,
            "claim and exact assignment stay separate"
        );
        let offered = worker
            .tickets
            .iter()
            .find(|row| row.assignment_id.as_deref() == Some("operation-A"))
            .unwrap();
        assert_eq!(offered.assignment_phase, Some(Phase::Offered));
        assert_eq!(offered.claim_expires_at, None);
        assert!(worker.tickets.iter().any(|row| row.ticket.native_id == "A"
            && row.assignment_id.is_none()
            && row.claim_expires_at == Some(260)));
        assert!(worker.tickets.iter().any(|row| {
            row.assignment_phase == Some(Phase::Ci)
                && row.handoff
                    == Some(HandoffEvidence::Code {
                        commit: "a".repeat(40),
                        completion_operation: None,
                    })
                && row
                    .integration_suspension
                    .as_ref()
                    .is_some_and(|suspension| suspension.main_commit == "b".repeat(40))
        }));
        assert_eq!(
            view.workers[2].availability,
            Availability::UnresolvedClaimHolder
        );
        assert_eq!(view.uncovered_sources, vec!["external-b"]);
        assert_eq!(view.workers[2].process_busy, None);
        snapshot
            .state
            .workers
            .get_mut("worker-a")
            .unwrap()
            .expires_at = 300;
        let reconnected = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), false);
        assert_eq!(reconnected.workers[1].availability, Availability::Live);
        assert_eq!(reconnected.workers[1].tickets.len(), 3);
    }

    #[test]
    fn hs2_dbecd0_only_explicit_terminal_binding_supplies_tool_and_busy_state() {
        let mut snapshot = snapshot();
        snapshot.state.workers.insert(
            "worker-a".into(),
            session(
                "worker-a",
                "gen-1",
                300,
                ReturnRoute::Terminal("connection-a".into()),
            ),
        );
        let observations = BTreeMap::from([
            (
                "connection-a".into(),
                ConnectionObservation {
                    connection_id: "connection-a".into(),
                    tool: "claude".into(),
                    kind: "pty".into(),
                    role: Some("worker".into()),
                    busy: Some(true),
                    observed_alive: Some(true),
                },
            ),
            (
                "connection-b".into(),
                ConnectionObservation {
                    connection_id: "connection-b".into(),
                    tool: "codex".into(),
                    kind: "app_server".into(),
                    role: Some("worker".into()),
                    busy: Some(false),
                    observed_alive: None,
                },
            ),
        ]);
        let view = WorkerView::from_snapshot(&snapshot, 250, &observations, true);
        assert_eq!(view.workers.len(), 2);
        let bound = view
            .workers
            .iter()
            .find(|row| row.id == "worker-a")
            .unwrap();
        assert_eq!(bound.connection_id.as_deref(), Some("connection-a"));
        assert_eq!(bound.tool.as_deref(), Some("claude"));
        assert_eq!(bound.process_busy, Some(true));
        assert_eq!(bound.connection_available, Some(true));
        assert_eq!(bound.connection_kind.as_deref(), Some("pty"));
        assert_eq!(bound.observed_alive, Some(true));
        let missing = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), true);
        assert_eq!(missing.workers[0].connection_available, Some(false));
        assert!(
            view.workers
                .iter()
                .any(|row| row.id == "connection:connection-b")
        );
        snapshot
            .state
            .workers
            .get_mut("worker-a")
            .unwrap()
            .return_route = ReturnRoute::HumanRelay;
        let no_binding = WorkerView::from_snapshot(&snapshot, 250, &observations, true);
        let unbound = no_binding
            .workers
            .iter()
            .find(|row| row.id == "worker-a")
            .unwrap();
        assert_eq!(unbound.tool, None);
        assert_eq!(unbound.process_busy, None);
        assert!(
            no_binding
                .workers
                .iter()
                .any(|row| row.id == "connection:connection-a")
        );
    }

    /// Hang guard for each step of an observed wait (HS2-QVWZDP). It bounds only
    /// a regression (a wait that never wakes) and is not a latency claim: setup
    /// under shared-host load has taken up to 28 s, so it allows twice that.
    const HANG_GUARD: Duration = Duration::from_secs(60);

    /// The longest a change-driven wait may run. Success returns on the event;
    /// this only bounds a missed wake-up, and stays below [`HANG_GUARD`].
    const CHANGE_WAIT: Duration = Duration::from_secs(30);

    struct ObservedWait {
        steps: mpsc::Receiver<WatchStep>,
        done: mpsc::Receiver<Snapshot>,
    }

    impl ObservedWait {
        fn start(
            observer: Coordinator,
            cursor: String,
            max_wait: Duration,
            cancelled: Option<std::sync::Arc<AtomicBool>>,
        ) -> Self {
            let (step_sender, steps) = mpsc::channel();
            let (done_sender, done) = mpsc::channel();
            std::thread::spawn(move || {
                let snapshot = observer
                    .watch_worker_snapshot_observed(
                        &cursor,
                        max_wait,
                        cancelled.as_deref(),
                        time::OffsetDateTime::now_utc,
                        &mut |step| step_sender.send(step).unwrap(),
                    )
                    .unwrap();
                done_sender.send(snapshot).unwrap();
            });
            Self { steps, done }
        }

        fn next_step(&self) -> WatchStep {
            self.steps
                .recv_timeout(HANG_GUARD)
                .expect("watch step within the hang guard")
        }

        /// The returned snapshot plus every step after those already read. The
        /// step channel closes only when the waiter's frame, including its
        /// filesystem watcher, has been dropped.
        fn finish(self) -> (Snapshot, Vec<WatchStep>) {
            let snapshot = self
                .done
                .recv_timeout(HANG_GUARD)
                .expect("wait returns within the hang guard");
            let mut rest = Vec::new();
            loop {
                match self.steps.recv_timeout(HANG_GUARD) {
                    Ok(step) => rest.push(step),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        panic!("waiter did not release its watcher")
                    }
                }
            }
            (snapshot, rest)
        }
    }

    #[test]
    fn hs2_r745nb_worker_watcher_preflight_keeps_storage_error() {
        let (root, mut coordinator) = crate::coordination::tests::fixture();
        coordinator.registry_home = root.path().join("not-a-directory");
        std::fs::write(&coordinator.registry_home, b"synthetic file").unwrap();
        let pool_path = coordinator.directory.join("state.json");
        let before = std::fs::read(&pool_path).unwrap();
        let diagnostic = std::fs::create_dir_all(&coordinator.registry_home)
            .unwrap_err()
            .to_string();

        let error = coordinator
            .watch_worker_snapshot("synthetic-cursor", Duration::ZERO)
            .unwrap_err();
        assert_eq!(error.code(), "storage");
        assert_eq!(error.status(), 503);
        assert_eq!(error.to_string(), diagnostic);
        assert_eq!(std::fs::read(pool_path).unwrap(), before);
    }

    #[test]
    fn hs2_dbecd0_cursor_replays_late_registration_without_network_polling() {
        let (root, coordinator) = crate::coordination::tests::fixture();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let initial = coordinator.snapshot(now).unwrap();
        let observer = Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("store"),
            root.path().join("home"),
        )
        .unwrap();
        let cursor = WorkerView::worker_state_cursor(&initial);
        let wait = ObservedWait::start(observer, cursor, CHANGE_WAIT, None);
        // Registering only after the watcher is armed proves the event wake-up
        // rather than the initial-read fast path (HS2-QVWZDP).
        assert_eq!(wait.next_step(), WatchStep::Armed);
        coordinator
            .register(
                Role::Worker,
                "late-worker",
                "gen-1",
                now,
                120,
                ReturnRoute::HumanRelay,
            )
            .unwrap();
        let (changed, steps) = wait.finish();
        assert_woken_by_rescan(&steps);
        assert_ne!(
            WorkerView::worker_state_cursor(&changed),
            WorkerView::worker_state_cursor(&initial)
        );
        assert!(changed.state.workers.contains_key("late-worker"));
        let immediate = coordinator
            .watch_worker_snapshot(&WorkerView::worker_state_cursor(&changed), Duration::ZERO)
            .unwrap();
        assert_eq!(immediate.cursor, changed.cursor);
    }

    /// HS2-HQJTR6: a worker view whose stream lags (held: the registration is accepted but
    /// neither its probe nor the write is delivered) still returns the late registration.
    /// The unproven watcher keeps the re-check reading, so the change is found by a rescan
    /// rather than at the request deadline, and the stream never reported anything.
    #[test]
    fn hs2_hqjtr6_a_lagging_stream_wakes_the_worker_view_by_its_recheck() {
        let (root, coordinator) = crate::coordination::tests::fixture();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let initial = coordinator.snapshot(now).unwrap();
        let observer = Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("store"),
            root.path().join("home"),
        )
        .unwrap();
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        stream.hold();
        *observer.stream.lock().unwrap() = Some(stream.clone());
        // HS2-6YGPF9: the re-check alone is under test, so the writer's direct wake is off.
        observer
            .producer_wake
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let cursor = WorkerView::worker_state_cursor(&initial);
        // A request deadline far beyond the hang guard: only a rescan can end this wait.
        let wait = ObservedWait::start(observer, cursor, HANG_GUARD * 10, None);
        assert_eq!(wait.next_step(), WatchStep::Armed);
        coordinator
            .register(
                Role::Worker,
                "late-worker",
                "gen-1",
                now,
                120,
                ReturnRoute::HumanRelay,
            )
            .unwrap();
        let (changed, steps) = wait.finish();
        assert_woken_by_rescan(&steps);
        assert!(changed.state.workers.contains_key("late-worker"));
        assert_eq!(
            stream.starts(),
            1,
            "the stream was registered and held throughout"
        );
    }

    #[test]
    fn hs2_w34cv2_n00s78_stream_status_reports_a_completed_snapshot_read() {
        let (_root, coordinator) = crate::coordination::tests::fixture();
        let now = time::OffsetDateTime::now_utc();
        let initial = coordinator.snapshot(now.unix_timestamp()).unwrap();
        let cursor = WorkerView::worker_state_cursor(&initial);
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        *coordinator.stream.lock().unwrap() = Some(stream.clone());
        let cancelled = AtomicBool::new(false);
        let mut steps = Vec::new();
        let returned = coordinator
            .watch_worker_snapshot_observed(
                &cursor,
                CHANGE_WAIT,
                Some(&cancelled),
                || now,
                &mut |step| {
                    steps.push(step);
                    if step == WatchStep::StreamStatus(WatchStatus::Live) {
                        stream.hold();
                        coordinator
                            .register(
                                Role::Worker,
                                "after-read-worker",
                                "gen-1",
                                now.unix_timestamp(),
                                120,
                                ReturnRoute::HumanRelay,
                            )
                            .unwrap();
                        cancelled.store(true, Ordering::Relaxed);
                    }
                },
            )
            .unwrap();
        assert!(
            coordinator
                .snapshot(now.unix_timestamp())
                .unwrap()
                .state
                .workers
                .contains_key("after-read-worker")
        );
        assert_eq!(
            WorkerView::worker_state_cursor(&returned),
            cursor,
            "a write after the reported read cannot enter that completed snapshot"
        );
        assert_eq!(steps.last(), Some(&WatchStep::Cancelled));
        assert!(!returned.state.workers.contains_key("after-read-worker"));
    }

    /// HS2-6YGPF9: a stream proven live that then falls behind (held after its probe was
    /// delivered, as `fseventsd` did under load in HS2-GE6B3K) reports nothing and no longer
    /// re-checks, so only the writer's direct wake can end this wait before its deadline.
    #[cfg(unix)]
    #[test]
    fn hs2_6ygpf9_a_stream_that_lags_after_proof_is_woken_by_the_writer() {
        let (root, coordinator) = crate::coordination::tests::fixture();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let initial = coordinator.snapshot(now).unwrap();
        let observer = Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("store"),
            root.path().join("home"),
        )
        .unwrap();
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        *observer.stream.lock().unwrap() = Some(stream.clone());
        let cursor = WorkerView::worker_state_cursor(&initial);
        // A request deadline far beyond the hang guard: only a wake can end this wait.
        let wait = ObservedWait::start(observer, cursor, HANG_GUARD * 10, None);
        assert_eq!(wait.next_step(), WatchStep::Armed);
        // Proven: the probe was delivered and the stream reported itself live. Re-checks
        // that ran before that read an unchanged pool and kept waiting.
        loop {
            let step = wait.next_step();
            if step == WatchStep::StreamStatus(WatchStatus::Live) {
                break;
            }
            assert!(
                matches!(step, WatchStep::IdleSlice | WatchStep::Rescanned),
                "{step:?}"
            );
        }
        stream.hold();
        coordinator
            .register(
                Role::Worker,
                "late-worker",
                "gen-1",
                now,
                120,
                ReturnRoute::HumanRelay,
            )
            .unwrap();
        let (changed, steps) = wait.finish();
        // HS2-N00S78: the post-proof read finished before the write. With the
        // stream held, only the supported Unix producer channel can rescan.
        assert_eq!(
            steps,
            vec![WatchStep::Rescanned],
            "woken by the write itself"
        );
        assert!(changed.state.workers.contains_key("late-worker"));
        assert_eq!(stream.starts(), 1, "the stream stayed registered and held");
    }

    /// HS2-W34CV2, HS2-N00S78: Windows has no producer channel. After a real
    /// stream proves itself and its snapshot read finishes, filesystem events
    /// must carry both pool and ticket writes without a fallback recheck.
    #[cfg(windows)]
    #[test]
    fn hs2_w34cv2_n00s78_windows_file_events_wake_pool_and_ticket_changes() {
        for ticket_write in [false, true] {
            let (root, coordinator) = crate::coordination::tests::fixture();
            let now = time::OffsetDateTime::now_utc().unix_timestamp();
            let initial = coordinator.snapshot(now).unwrap();
            let cursor = WorkerView::worker_state_cursor(&initial);
            let observer = Coordinator::open_with_registry_home(
                &root.path().join("project"),
                &root.path().join("store"),
                root.path().join("home"),
            )
            .unwrap();
            let unsupported = observer
                .wake
                .listen(|_| {})
                .expect_err("Windows does not provide a producer wake channel");
            assert_eq!(unsupported.kind(), std::io::ErrorKind::Unsupported);
            let wait = ObservedWait::start(observer, cursor.clone(), HANG_GUARD * 10, None);
            assert_eq!(wait.next_step(), WatchStep::Armed);
            let proof_deadline = Instant::now() + HANG_GUARD;
            loop {
                let step = wait
                    .steps
                    .recv_timeout(proof_deadline.saturating_duration_since(Instant::now()))
                    .expect("the real Windows stream proves live within the hang guard");
                if step == WatchStep::StreamStatus(WatchStatus::Live) {
                    break;
                }
                assert!(
                    matches!(
                        step,
                        WatchStep::Rescanned | WatchStep::StreamStatus(WatchStatus::Refused)
                    ),
                    "waiting for real stream proof: {step:?}"
                );
            }
            let created_slug = if ticket_write {
                let store =
                    hotsheet_ticketing::FsStore::open_without_maintenance(&coordinator.source)
                        .unwrap();
                Some(
                    hotsheet_ticketing::ops::create(
                        &store,
                        hotsheet_model::Ulid::new(),
                        "HS",
                        hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
                        hotsheet_ticketing::NewTicket {
                            title: "synthetic Windows ready ticket".into(),
                            up_next: true,
                            ..hotsheet_ticketing::NewTicket::default()
                        },
                    )
                    .unwrap()
                    .slug,
                )
            } else {
                coordinator
                    .register(
                        Role::Worker,
                        "windows-event-worker",
                        "gen-1",
                        now,
                        120,
                        ReturnRoute::HumanRelay,
                    )
                    .unwrap();
                None
            };
            let (changed, steps) = wait.finish();
            assert!(
                !steps.is_empty() && steps.iter().all(|step| *step == WatchStep::Rescanned),
                "the proven Windows stream rescanned after the write: {steps:?}"
            );
            assert_ne!(WorkerView::worker_state_cursor(&changed), cursor);
            if let Some(slug) = created_slug {
                assert!(
                    changed
                        .local_queue
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .any(|entry| entry.slug == slug)
                );
            } else {
                assert!(changed.state.workers.contains_key("windows-event-worker"));
            }
        }
    }

    #[test]
    fn hs2_0bj1a3_policy_only_goal_change_wakes_worker_view_without_a_batch() {
        use crate::coordination::development_strategy::{DevelopmentPolicy, DevelopmentPreset};
        use crate::coordination::strategy::StrategyPolicy;
        let (root, coordinator) = crate::coordination::tests::fixture();
        let settings = hotsheet_ticketing::Settings::for_project(root.path().join("project"));
        let mut integration = StrategyPolicy::default();
        integration
            .allow(IntegrationStrategy::CiStaged, "synthetic cadence")
            .unwrap();
        integration.write(&settings).unwrap();
        let mut policy = DevelopmentPolicy {
            default: DevelopmentPreset::SteadyMain,
            configured: true,
            ..DevelopmentPolicy::default()
        };
        policy.write(&settings).unwrap();
        let first = coordinator
            .snapshot(time::OffsetDateTime::now_utc().unix_timestamp())
            .unwrap();
        assert_eq!(
            first
                .batches
                .as_ref()
                .unwrap()
                .cadence
                .as_ref()
                .unwrap()
                .goal_minutes,
            360
        );
        let observer = Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("store"),
            root.path().join("home"),
        )
        .unwrap();
        let wait = ObservedWait::start(
            observer,
            WorkerView::worker_state_cursor(&first),
            CHANGE_WAIT,
            None,
        );
        assert_eq!(wait.next_step(), WatchStep::Armed);
        policy.green_main_goal_minutes = 90;
        policy.write(&settings).unwrap();
        let (changed, steps) = wait.finish();
        assert_woken_by_rescan(&steps);
        assert_eq!(
            changed
                .batches
                .as_ref()
                .unwrap()
                .cadence
                .as_ref()
                .unwrap()
                .goal_minutes,
            90
        );
        assert_ne!(
            WorkerView::worker_state_cursor(&first),
            WorkerView::worker_state_cursor(&changed)
        );
    }

    #[test]
    fn hs2_0bj1a3_first_policy_file_creation_wakes_worker_view() {
        use crate::coordination::development_strategy::{DevelopmentPolicy, DevelopmentPreset};
        use crate::coordination::strategy::StrategyPolicy;
        let (root, coordinator) = crate::coordination::tests::fixture();
        let initial = coordinator
            .snapshot(time::OffsetDateTime::now_utc().unix_timestamp())
            .unwrap();
        let observer = Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("store"),
            root.path().join("home"),
        )
        .unwrap();
        let wait = ObservedWait::start(
            observer,
            WorkerView::worker_state_cursor(&initial),
            CHANGE_WAIT,
            None,
        );
        assert_eq!(wait.next_step(), WatchStep::Armed);
        let settings = hotsheet_ticketing::Settings::for_project(root.path().join("project"));
        let mut integration = StrategyPolicy::default();
        integration
            .allow(IntegrationStrategy::CiStaged, "synthetic first policy")
            .unwrap();
        integration.write(&settings).unwrap();
        DevelopmentPolicy {
            default: DevelopmentPreset::SteadyMain,
            configured: true,
            ..DevelopmentPolicy::default()
        }
        .write(&settings)
        .unwrap();
        let (changed, steps) = wait.finish();
        assert_woken_by_rescan(&steps);
        assert_eq!(
            changed
                .batches
                .as_ref()
                .unwrap()
                .cadence
                .as_ref()
                .unwrap()
                .goal_minutes,
            360
        );
    }

    #[test]
    fn hs2_dbecd0_exact_lease_renewal_changes_cursor_and_wakes_waiter() {
        let (root, coordinator) = crate::coordination::tests::fixture();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        coordinator
            .register(
                Role::Worker,
                "worker-a",
                "gen-a",
                now,
                120,
                ReturnRoute::HumanRelay,
            )
            .unwrap();
        let first = coordinator.snapshot(now).unwrap();
        let first_cursor = WorkerView::worker_state_cursor(&first);
        let observer = Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("store"),
            root.path().join("home"),
        )
        .unwrap();
        let waiting = ObservedWait::start(observer, first_cursor, CHANGE_WAIT, None);
        assert_eq!(waiting.next_step(), WatchStep::Armed);
        coordinator
            .register(
                Role::Worker,
                "worker-a",
                "gen-a",
                now + 1,
                120,
                ReturnRoute::HumanRelay,
            )
            .unwrap();
        let (renewed, steps) = waiting.finish();
        assert_woken_by_rescan(&steps);
        assert_eq!(
            renewed.cursor, first.cursor,
            "shared status cursor intentionally normalizes live leases"
        );
        assert_ne!(
            WorkerView::worker_state_cursor(&renewed),
            WorkerView::worker_state_cursor(&first)
        );
        assert!(
            renewed.state.workers["worker-a"].expires_at
                > first.state.workers["worker-a"].expires_at
        );
    }

    #[test]
    fn hs2_dbecd0_same_ticket_retains_distinct_blocked_and_offered_operations() {
        let mut snapshot = snapshot();
        snapshot.state.workers.insert(
            "worker-a".into(),
            session("worker-a", "gen-a", 300, ReturnRoute::HumanRelay),
        );
        let mut blocked = assignment("worker-a", "gen-a", "A", Phase::Blocked);
        blocked.id = "blocked-old".into();
        let mut offered = assignment("worker-a", "gen-a", "A", Phase::Offered);
        offered.id = "offered-new".into();
        snapshot
            .state
            .assignments
            .insert(blocked.id.clone(), blocked);
        snapshot
            .state
            .assignments
            .insert(offered.id.clone(), offered);
        let view = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), false);
        let tickets = &view.workers[0].tickets;
        assert_eq!(tickets.len(), 2);
        assert!(tickets.iter().any(|ticket| ticket.assignment_id.as_deref()
            == Some("blocked-old")
            && ticket.assignment_phase == Some(Phase::Blocked)));
        assert!(tickets.iter().any(|ticket| ticket.assignment_id.as_deref()
            == Some("offered-new")
            && ticket.assignment_phase == Some(Phase::Offered)));
    }

    #[test]
    fn hs2_x02h47_expiry_delay_uses_the_fractional_wall_clock() {
        let expiry = crate::coordination::tests::NOW;
        let boundary = time::OffsetDateTime::from_unix_timestamp(expiry).unwrap();
        assert_eq!(
            expiry_delay(expiry, boundary - time::Duration::milliseconds(25)),
            Duration::from_millis(25)
        );
        assert_eq!(expiry_delay(expiry, boundary), Duration::ZERO);
        assert_eq!(
            expiry_delay(expiry, boundary + time::Duration::milliseconds(25)),
            Duration::ZERO
        );
    }

    #[test]
    fn hs2_x02h47_expiry_crossing_a_cancellation_slice_replays_the_cursor() {
        use std::cell::Cell;
        use time::{Duration as WallDuration, OffsetDateTime};

        for advance_ms in [Some(0), Some(125), None] {
            let (_root, coordinator) = crate::coordination::tests::fixture();
            let registered_at = crate::coordination::tests::NOW;
            let lease_seconds = 20;
            let expires_at =
                OffsetDateTime::from_unix_timestamp(registered_at + lease_seconds).unwrap();
            coordinator
                .register(
                    Role::Worker,
                    "short-worker",
                    "gen-1",
                    registered_at,
                    lease_seconds,
                    ReturnRoute::HumanRelay,
                )
                .unwrap();
            coordinator
                .register(
                    Role::Integrator,
                    "integrator",
                    "gen-1",
                    registered_at,
                    120,
                    ReturnRoute::HumanRelay,
                )
                .unwrap();

            let stream = hotsheet_jobs::watch::InProcessStream::default();
            *coordinator.stream.lock().unwrap() = Some(stream.clone());
            let clock = Cell::new(if advance_ms.is_some() {
                expires_at - WallDuration::milliseconds(750)
            } else {
                expires_at
            });
            let initial = coordinator.snapshot(clock.get().unix_timestamp()).unwrap();
            let cursor = WorkerView::worker_state_cursor(&initial);
            assert!(initial.live_integrator);
            assert_eq!(
                initial.live_workers.iter().any(|id| id == "short-worker"),
                advance_ms.is_some()
            );

            let cancelled = AtomicBool::new(false);
            let mut live = false;
            let mut steps = Vec::new();
            let result = coordinator
                .watch_worker_snapshot_observed(
                    &cursor,
                    CHANGE_WAIT,
                    Some(&cancelled),
                    || clock.get(),
                    &mut |step| {
                        if step == WatchStep::StreamStatus(WatchStatus::Live) {
                            live = true;
                            stream.hold();
                        }
                        if live {
                            steps.push(step);
                        }
                        if live && step == WatchStep::IdleSlice {
                            match advance_ms {
                                Some(ms) if clock.get() < expires_at => {
                                    clock.set(expires_at + WallDuration::milliseconds(ms));
                                }
                                // A second idle slice means the timed cursor wake was lost.
                                _ => cancelled.store(true, Ordering::Relaxed),
                            }
                        }
                    },
                )
                .unwrap();

            assert!(result.live_integrator);
            assert!(!result.live_workers.iter().any(|id| id == "short-worker"));
            let view = WorkerView::from_snapshot(
                &result,
                clock.get().unix_timestamp(),
                &BTreeMap::new(),
                false,
            );
            assert_eq!(view.past_workers, 1);
            assert!(!view.workers.iter().any(|row| row.id == "short-worker"));
            if advance_ms.is_some() {
                assert_ne!(WorkerView::worker_state_cursor(&result), cursor);
                assert_eq!(
                    steps,
                    [
                        WatchStep::StreamStatus(WatchStatus::Live),
                        WatchStep::IdleSlice,
                        WatchStep::Rescanned
                    ],
                );
            } else {
                assert_eq!(WorkerView::worker_state_cursor(&result), cursor);
                assert_eq!(
                    steps,
                    [
                        WatchStep::StreamStatus(WatchStatus::Live),
                        WatchStep::IdleSlice,
                        WatchStep::Cancelled
                    ],
                );
            }
        }
    }

    #[test]
    fn hs2_dbecd0_cancelled_wait_releases_watcher_without_idle_rescan() {
        let (root, coordinator) = crate::coordination::tests::fixture();
        let initial = coordinator
            .snapshot(time::OffsetDateTime::now_utc().unix_timestamp())
            .unwrap();
        let cursor = WorkerView::worker_state_cursor(&initial);
        let cancelled = std::sync::Arc::new(AtomicBool::new(false));
        let observer = Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("store"),
            root.path().join("home"),
        )
        .unwrap();
        // HS2-2WBKA9: idle-slice behaviour is consumer logic, so it runs on the in-process
        // stream. On the real one a backlogged `fseventsd` kept the stream unproven past
        // the re-check interval (HS2-HQJTR6 reads then, by design) or delivered a late
        // or dropped-event flag after it went live, and either read looked like an idle
        // rescan under load. Nothing reports on this stream but its own probe.
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        *observer.stream.lock().unwrap() = Some(stream.clone());
        // An hour-long wait can return with an unchanged cursor within the hang
        // guard only through cancellation, so no wall-clock bound is needed to
        // tell cancellation from timeout under host load (HS2-QVWZDP).
        let waiting = ObservedWait::start(
            observer,
            cursor,
            Duration::from_secs(3600),
            Some(cancelled.clone()),
        );
        assert_eq!(waiting.next_step(), WatchStep::Armed);
        // HS2-JE63XJ: the stream goes live on its own thread, at any time after the
        // wait is armed, and that one read is reported as `StreamStatus`. Until then the
        // HS2-HQJTR6 re-check may read (`Rescanned`), which is not an idle check. Wait for
        // it, then cancel only once the live wait has idled through a check slice, so the
        // flag interrupts a real wait and the idle slice is shown not to rescan.
        let mut before = Vec::new();
        loop {
            let step = waiting.next_step();
            if step == WatchStep::StreamStatus(WatchStatus::Live) {
                break;
            }
            before.push(step);
        }
        assert!(
            before
                .iter()
                .all(|step| matches!(step, WatchStep::IdleSlice | WatchStep::Rescanned)),
            "only idle slices and re-checks before the stream is live: {before:?}"
        );
        assert_eq!(waiting.next_step(), WatchStep::IdleSlice);
        cancelled.store(true, Ordering::Relaxed);
        let (resumed, steps) = waiting.finish();
        assert_eq!(resumed.cursor, initial.cursor);
        let (last, idle) = steps.split_last().expect("cancellation step");
        assert_eq!(*last, WatchStep::Cancelled);
        assert!(
            idle.iter().all(|step| *step == WatchStep::IdleSlice),
            "idle checks of a live wait never rescan the source: {steps:?}"
        );
        assert_eq!(stream.starts(), 1, "one registration for the whole wait");
    }

    /// The wait woke by reading the source: on the change's event, or (HS2-JE63XJ) on
    /// the stream going live after the change, which reads it too. Never by an idle slice.
    fn assert_woken_by_rescan(steps: &[WatchStep]) {
        assert!(
            !steps.is_empty()
                && steps
                    .iter()
                    .all(|step| matches!(step, WatchStep::Rescanned | WatchStep::StreamStatus(_))),
            "an armed wait wakes only by rescanning on the change: {steps:?}"
        );
    }

    #[test]
    fn hs2_v9bxwf_finished_assignments_and_past_workers_leave_the_default_view() {
        let mut snapshot = snapshot();
        snapshot.state.integrator =
            Some(session("integrator", "gen-1", 300, ReturnRoute::HumanRelay));
        for (id, expires) in [
            ("stale", 100),
            ("active", 100),
            ("idle", 100),
            ("live", 300),
        ] {
            snapshot.state.workers.insert(
                id.into(),
                session(id, "gen-1", expires, ReturnRoute::HumanRelay),
            );
        }
        // A review-returned code handoff on a closed ticket.
        let mut returned = assignment("stale", "gen-1", "F", Phase::Blocked);
        returned.commit = Some("a".repeat(40));
        returned.handoff = Some(HandoffEvidence::Code {
            commit: "a".repeat(40),
            completion_operation: None,
        });
        returned.recovery_note = Some("note-r".into());
        assert!(returned.returned_for_review());
        let open = assignment("active", "gen-1", "G", Phase::Handoff);
        // An unregistered holder whose only record is a findings handoff on a closed ticket.
        let mut ghost = assignment("ghost", "gen-0", "H", Phase::Handoff);
        ghost.handoff = Some(HandoffEvidence::Findings {
            note_id: "note-f".into(),
        });
        for a in [returned, open, ghost] {
            snapshot.state.assignments.insert(a.id.clone(), a);
        }
        snapshot.finished_assignments = vec!["operation-F".into(), "operation-H".into()];
        let view = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), false);
        let ids: Vec<_> = view.workers.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["integrator", "active", "live"]);
        assert_eq!(view.past_workers, 2, "stale and idle are past workers");
        assert_eq!(view.workers[1].availability, Availability::Disconnected);
        assert_eq!(view.workers[1].tickets.len(), 1);
        assert!(
            !view
                .workers
                .iter()
                .any(|row| row.availability == Availability::UnresolvedClaimHolder),
            "a holder whose only records are finished is not an unresolved row"
        );

        let all = WorkerView::from_snapshot_including_past(&snapshot, 250, &BTreeMap::new(), false);
        let ids: Vec<_> = all.workers.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["integrator", "active", "idle", "live", "stale"]);
        assert_eq!(all.past_workers, 2);
        assert!(
            all.workers
                .iter()
                .all(|row| row.id != "stale" || row.tickets.is_empty())
        );
        assert_eq!(
            all.cursor, view.cursor,
            "the option never changes the cursor"
        );

        // Reopening the ticket (finished set empties) restores the held record and worker.
        snapshot.finished_assignments.clear();
        let reopened = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), false);
        let ids: Vec<_> = reopened.workers.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["integrator", "active", "live", "stale", "ghost"]);
        assert_eq!(reopened.past_workers, 1);
        // HS2-ESFNC1: the unregistered holder holds no live claim, so it is disconnected.
        assert_eq!(reopened.workers[4].availability, Availability::Disconnected);

        // A renewed lease or an observed live connection is never past.
        snapshot.finished_assignments = vec!["operation-F".into(), "operation-H".into()];
        snapshot.state.workers.get_mut("idle").unwrap().return_route =
            ReturnRoute::Terminal("connection-idle".into());
        let observed = BTreeMap::from([(
            "connection-idle".into(),
            ConnectionObservation {
                connection_id: "connection-idle".into(),
                tool: "claude".into(),
                kind: "pty".into(),
                role: Some("worker".into()),
                busy: Some(false),
                observed_alive: Some(true),
            },
        )]);
        let connected = WorkerView::from_snapshot(&snapshot, 250, &observed, true);
        assert!(connected.workers.iter().any(|row| row.id == "idle"));
        assert_eq!(connected.past_workers, 1);
        snapshot.state.workers.get_mut("stale").unwrap().expires_at = 400;
        let renewed = WorkerView::from_snapshot(&snapshot, 250, &observed, true);
        assert!(renewed.workers.iter().any(|row| row.id == "stale"
            && row.availability == Availability::Live
            && row.tickets.is_empty()));
        assert_eq!(renewed.past_workers, 0);
    }

    /// HS2-WMTD66: a stream proven live that then falls behind reports no ticket-store write,
    /// so a ticket change (a new Up Next ticket, a claim or a release) reaches a waiter only
    /// when the ticket writer wakes it directly, as pool writers do (HS2-6YGPF9).
    #[cfg(unix)]
    #[test]
    fn hs2_wmtd66_a_ticket_write_wakes_a_waiter_whose_stream_lags_after_proof() {
        let (root, coordinator) = crate::coordination::tests::fixture();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let initial = coordinator.snapshot(now).unwrap();
        let observer = Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("store"),
            root.path().join("home"),
        )
        .unwrap();
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        *observer.stream.lock().unwrap() = Some(stream.clone());
        let cursor = WorkerView::worker_state_cursor(&initial);
        // A request deadline far beyond the hang guard: only a wake can end this wait.
        let wait = ObservedWait::start(observer, cursor, HANG_GUARD * 10, None);
        assert_eq!(wait.next_step(), WatchStep::Armed);
        loop {
            let step = wait.next_step();
            if step == WatchStep::StreamStatus(WatchStatus::Live) {
                break;
            }
            assert!(
                matches!(step, WatchStep::IdleSlice | WatchStep::Rescanned),
                "{step:?}"
            );
        }
        stream.hold();
        let started = std::time::Instant::now();
        let store =
            hotsheet_ticketing::FsStore::open_without_maintenance(&coordinator.source).unwrap();
        let created = hotsheet_ticketing::ops::create(
            &store,
            hotsheet_model::Ulid::new(),
            "HS",
            hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            hotsheet_ticketing::NewTicket {
                title: "synthetic ready ticket".into(),
                up_next: true,
                ..hotsheet_ticketing::NewTicket::default()
            },
        )
        .unwrap();
        let (changed, steps) = wait.finish();
        let elapsed = started.elapsed();
        assert_eq!(
            steps,
            vec![WatchStep::Rescanned],
            "woken by the ticket write itself after {elapsed:?}"
        );
        assert!(
            changed
                .local_queue
                .as_deref()
                .unwrap_or_default()
                .iter()
                .any(|entry| entry.slug == created.slug),
            "the wake read the new ticket"
        );
        assert_eq!(stream.starts(), 1, "the stream stayed registered and held");
    }

    /// HS2-ESFNC1: a worker that left the pool after handing off is disconnected while
    /// its handoffs wait on CI. Only a live claim makes an unregistered holder an
    /// unresolved claim holder.
    #[test]
    fn departed_worker_without_a_live_claim_is_disconnected() {
        let mut snapshot = snapshot();
        snapshot.state.integrator = Some(session(
            "integrator",
            "gen-i",
            1_000,
            ReturnRoute::HumanRelay,
        ));
        for (worker, id, phase) in [
            ("left", "A", Phase::Ci),
            ("left", "B", Phase::Handoff),
            ("interrupted", "C", Phase::Offered),
            ("claiming", "D", Phase::Ci),
        ] {
            let mut record = assignment(worker, "gen-1", id, phase);
            record.commit = Some("a".repeat(40));
            snapshot.state.assignments.insert(record.id.clone(), record);
        }
        snapshot.live_claims.push(LiveClaim {
            ticket: ticket("E"),
            worker: "claiming".into(),
            expires_at: 300,
            started_phase: None,
            eta_at: None,
        });
        snapshot.live_claims.push(LiveClaim {
            ticket: ticket("F"),
            worker: "claim-only".into(),
            expires_at: 300,
            started_phase: None,
            eta_at: None,
        });
        let view = WorkerView::from_snapshot(&snapshot, 250, &BTreeMap::new(), false);
        let availability = |id: &str| {
            view.workers
                .iter()
                .find(|row| row.id == id)
                .unwrap_or_else(|| panic!("{id} has a row"))
                .availability
        };
        assert_eq!(availability("left"), Availability::Disconnected);
        assert_eq!(
            view.workers
                .iter()
                .find(|row| row.id == "left")
                .unwrap()
                .tickets
                .len(),
            2,
            "the departed worker keeps both retained records"
        );
        assert_eq!(availability("interrupted"), Availability::Disconnected);
        assert_eq!(
            availability("claiming"),
            Availability::UnresolvedClaimHolder
        );
        assert_eq!(
            availability("claim-only"),
            Availability::UnresolvedClaimHolder
        );

        // Once the live claim lapses out of the snapshot, the holder is disconnected too.
        snapshot
            .live_claims
            .retain(|claim| claim.worker != "claiming");
        let lapsed = WorkerView::from_snapshot(&snapshot, 400, &BTreeMap::new(), false);
        assert_eq!(
            lapsed
                .workers
                .iter()
                .find(|row| row.id == "claiming")
                .unwrap()
                .availability,
            Availability::Disconnected
        );
    }
}
