//! Durable strict-preference starvation episodes (HS2-JXQJKR).
//!
//! The live assignment authority observes the unmatched set in its ordinary `next` loop.
//! Readers project the current unmatched set against the ledger without recording an
//! observation, and only the authority claims a notification for a newly mature episode.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use hotsheet_ticketing::TicketRef;
use serde::{Deserialize, Serialize};

use super::contract::{Authority, QueueEntry, Role, State};
use super::{CoordinationError, Coordinator, Snapshot, WaitRequest};

pub(super) const LEDGER_FILE: &str = "starvation.json";
const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Episode {
    sequence: u64,
    unmatched_since: i64,
    notification: NotificationState,
}

/// The episode's durable notification state. `attempting` precedes external delivery;
/// a subsequent authority observation can distinguish an interrupted attempt from a
/// failure known to have happened before dispatch, which remains safe to retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationState {
    Pending,
    Attempting,
    Routed,
    NoRoute,
    DeliveryFailed,
    Retryable,
    Uncertain,
}

/// Result reported by the caller's existing notifier dispatcher, outside the pool lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeOutcome {
    Routed,
    NoRoute,
    DeliveryFailed,
    RetryableBeforeDispatch,
}

impl From<NoticeOutcome> for NotificationState {
    fn from(outcome: NoticeOutcome) -> Self {
        match outcome {
            NoticeOutcome::Routed => Self::Routed,
            NoticeOutcome::NoRoute => Self::NoRoute,
            NoticeOutcome::DeliveryFailed => Self::DeliveryFailed,
            NoticeOutcome::RetryableBeforeDispatch => Self::Retryable,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ledger {
    version: u32,
    sequence: u64,
    // The local queue supplies qualified provider identities, so a deleted ticket and
    // a newly created ticket with the same slug cannot share an episode.
    active: BTreeMap<String, Episode>,
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            version: VERSION,
            sequence: 0,
            active: BTreeMap::new(),
        }
    }
}

/// The same structured blocker shown in status, the dispatcher and Workers view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StarvingTicket {
    pub slug: String,
    pub unmatched_since: i64,
    pub age_seconds: u64,
    /// All current idle workers' strict sets, which collectively exclude this ticket.
    pub strict_filters: BTreeMap<String, String>,
    /// Whether this episode's notification was routed, failed or may need attention.
    pub notification_state: NotificationState,
}

/// One authority-claimed notifier event. The durable sequence distinguishes two
/// episodes even if a ticket becomes unmatched twice in the same whole second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub ticket: TicketRef,
    pub starving: StarvingTicket,
    pub sequence: u64,
}

#[derive(Default)]
pub(super) struct Observation {
    pub changed: bool,
    pub notice: Option<Notice>,
}

#[derive(Default)]
pub(super) struct Projection {
    pub tickets: Vec<StarvingTicket>,
    pub deadline: Option<i64>,
    // A semantic cursor names an episode, threshold crossing and notification state.
    // It never includes a ticking age.
    pub cursor_facts: Vec<(String, u64, i64, bool, NotificationState)>,
}

fn unmatched_entries<'a>(queue: Option<&'a [QueueEntry]>, slugs: &[String]) -> Vec<&'a QueueEntry> {
    if slugs.is_empty() {
        return Vec::new();
    }
    let by_slug: BTreeMap<_, _> = queue
        .unwrap_or_default()
        .iter()
        .map(|entry| (entry.slug.as_str(), entry))
        .collect();
    slugs
        .iter()
        .filter_map(|slug| by_slug.get(slug.as_str()).copied())
        .collect()
}

fn strict_filters(state: &State, live_workers: &[String]) -> BTreeMap<String, String> {
    live_workers
        .iter()
        .filter_map(|worker| state.workers.get(worker))
        .filter(|session| session.preferences.is_strict())
        .map(|session| (session.id.clone(), session.preferences.strict_summary()))
        .collect()
}

fn deadline(episode: &Episode, delay: u32) -> i64 {
    episode.unmatched_since.saturating_add(i64::from(delay))
}

fn starving_ticket(
    entry: &QueueEntry,
    episode: &Episode,
    strict_filters: &BTreeMap<String, String>,
    now: i64,
) -> StarvingTicket {
    StarvingTicket {
        slug: entry.slug.clone(),
        unmatched_since: episode.unmatched_since,
        age_seconds: u64::try_from(now.saturating_sub(episode.unmatched_since)).unwrap_or_default(),
        strict_filters: strict_filters.clone(),
        notification_state: episode.notification,
    }
}

impl Ledger {
    pub(super) fn project(
        &self,
        queue: Option<&[QueueEntry]>,
        slugs: &[String],
        state: &State,
        live_workers: &[String],
        delay: u32,
        now: i64,
    ) -> Projection {
        let mut projection = Projection::default();
        if self.active.is_empty() || state.stopped.is_some() {
            return projection;
        }
        let filters = strict_filters(state, live_workers);
        for entry in unmatched_entries(queue, slugs) {
            let key = entry.ticket.qualified();
            let Some(episode) = self.active.get(&key) else {
                continue;
            };
            let at = deadline(episode, delay);
            let mature = now >= at;
            projection
                .cursor_facts
                .push((key, episode.sequence, at, mature, episode.notification));
            if mature {
                projection
                    .tickets
                    .push(starving_ticket(entry, episode, &filters, now));
            } else {
                projection.deadline = Some(projection.deadline.map_or(at, |prior| prior.min(at)));
            }
        }
        projection
    }

    fn observe(
        &mut self,
        snapshot: &Snapshot,
        at: i64,
        attempted: Option<&BTreeSet<u64>>,
    ) -> Result<Option<Notice>, CoordinationError> {
        // An unsupported source is unknown, not evidence that an episode resolved.
        let Some(queue) = snapshot.local_queue.as_deref() else {
            return Ok(None);
        };
        let entries = if snapshot.state.stopped.is_some() {
            Vec::new()
        } else {
            unmatched_entries(Some(queue), &snapshot.unmatched_tickets)
        };
        let current: BTreeSet<_> = entries
            .iter()
            .map(|entry| entry.ticket.qualified())
            .collect();
        self.active.retain(|key, _| current.contains(key));
        let filters = strict_filters(&snapshot.state, &snapshot.live_workers);
        let mut notice = None;
        for entry in entries {
            let key = entry.ticket.qualified();
            let episode = match self.active.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    self.sequence = self.sequence.checked_add(1).ok_or_else(|| {
                        CoordinationError::Corrupt(
                            "starvation episode sequence is exhausted".into(),
                        )
                    })?;
                    entry.insert(Episode {
                        sequence: self.sequence,
                        unmatched_since: at,
                        notification: NotificationState::Pending,
                    })
                }
            };
            let Some(attempted) = attempted else {
                continue;
            };
            if episode.notification == NotificationState::Attempting
                && !attempted.contains(&episode.sequence)
            {
                // A previous authority wait ended before recording a result. It may
                // have reached a channel; never replay an uncertain external delivery.
                episode.notification = NotificationState::Uncertain;
            }
            if notice.is_none()
                && at >= deadline(episode, snapshot.starvation_delay_seconds)
                && matches!(
                    episode.notification,
                    NotificationState::Pending | NotificationState::Retryable
                )
                && !attempted.contains(&episode.sequence)
            {
                notice = Some(Notice {
                    ticket: entry.ticket.clone(),
                    starving: starving_ticket(entry, episode, &filters, at),
                    sequence: episode.sequence,
                });
            }
        }
        Ok(notice)
    }
}

fn live_authority(state: &State, request: &WaitRequest, now: i64) -> bool {
    let role = match state.authority {
        Authority::Integrator => Role::Integrator,
        Authority::Dispatcher => Role::Dispatcher,
    };
    request.role == role
        && Coordinator::assignment_authority(state, &request.id, &request.generation, now).is_ok()
}

impl Coordinator {
    /// Read only, under the caller's existing pool lock, alongside the pool's state.
    pub(super) fn starvation_ledger_locked(&self) -> Result<Ledger, CoordinationError> {
        let path = self.directory.join(LEDGER_FILE);
        let ledger: Ledger = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                CoordinationError::Corrupt(format!("invalid starvation ledger: {error}"))
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Ledger::default());
            }
            Err(error) => return Err(error.into()),
        };
        if ledger.version != VERSION {
            return Err(CoordinationError::UnsupportedVersion(format!(
                "starvation ledger version {} is not supported",
                ledger.version
            )));
        }
        let mut sequences = BTreeSet::new();
        if ledger.active.iter().any(|(key, episode)| {
            key.is_empty()
                || episode.sequence == 0
                || episode.sequence > ledger.sequence
                || !sequences.insert(episode.sequence)
        }) {
            return Err(CoordinationError::Corrupt(
                "invalid starvation episode identity".into(),
            ));
        }
        Ok(ledger)
    }

    /// Only the registered, still-live assignment authority can maintain the ledger.
    /// Compare the semantic pool state with the sampled snapshot before acting, and
    /// evaluate authority at lock acquisition so a stale/replaced generation cannot write.
    pub(super) fn observe_starvation(
        &self,
        request: &WaitRequest,
        snapshot: &Snapshot,
        sampled_at: i64,
        clock: &dyn Fn() -> i64,
        attempted: Option<&BTreeSet<u64>>,
    ) -> Result<Observation, CoordinationError> {
        if request.role == Role::Worker
            || (snapshot.unmatched_tickets.is_empty() && !self.directory.join(LEDGER_FILE).exists())
        {
            return Ok(Observation::default());
        }
        let observed_cursor = Self::state_cursor(&snapshot.state, sampled_at)?;
        self.change_transaction(|state| {
            let current = clock();
            if !live_authority(state, request, current)
                || Self::state_cursor(state, current)? != observed_cursor
            {
                return Ok(Observation::default());
            }
            let mut ledger = self.starvation_ledger_locked()?;
            let before = ledger.clone();
            let notice = ledger.observe(snapshot, sampled_at, attempted)?;
            let changed = ledger != before;
            if changed {
                self.persist_pool_json(&ledger, &self.directory.join(LEDGER_FILE))?;
            }
            Ok(Observation { changed, notice })
        })
    }

    /// Claim just one exact episode immediately before dispatch. Other discovered
    /// episodes stay pending if the process dies during this one channel delivery.
    pub(super) fn claim_starvation_notice(
        &self,
        request: &WaitRequest,
        notice: &Notice,
        snapshot: &Snapshot,
        sampled_at: i64,
        clock: &dyn Fn() -> i64,
    ) -> Result<bool, CoordinationError> {
        let observed_cursor = Self::state_cursor(&snapshot.state, sampled_at)?;
        let current_unmatched = snapshot.unmatched_tickets.contains(&notice.starving.slug)
            && snapshot
                .local_queue
                .as_deref()
                .is_some_and(|queue| queue.iter().any(|entry| entry.ticket == notice.ticket));
        if !current_unmatched || snapshot.state.stopped.is_some() {
            return Ok(false);
        }
        self.change_transaction(|state| {
            let current = clock();
            if !live_authority(state, request, current)
                || Self::state_cursor(state, current)? != observed_cursor
            {
                return Ok(false);
            }
            let mut ledger = self.starvation_ledger_locked()?;
            let Some(episode) = ledger.active.get_mut(&notice.ticket.qualified()) else {
                return Ok(false);
            };
            if episode.sequence != notice.sequence
                || episode.unmatched_since != notice.starving.unmatched_since
                || sampled_at < deadline(episode, snapshot.starvation_delay_seconds)
                || !matches!(
                    episode.notification,
                    NotificationState::Pending | NotificationState::Retryable
                )
            {
                return Ok(false);
            }
            episode.notification = NotificationState::Attempting;
            self.persist_pool_json(&ledger, &self.directory.join(LEDGER_FILE))?;
            Ok(true)
        })
    }

    /// Record the outcome of an exact claimed event only while this wait still owns
    /// assignment authority. A resolved/replaced episode never receives a late result.
    pub(super) fn finish_starvation_notice(
        &self,
        request: &WaitRequest,
        notice: &Notice,
        outcome: NoticeOutcome,
        clock: &dyn Fn() -> i64,
    ) -> Result<(), CoordinationError> {
        self.change_transaction(|state| {
            if !live_authority(state, request, clock()) {
                return Ok(());
            }
            let mut ledger = self.starvation_ledger_locked()?;
            let Some(episode) = ledger.active.get_mut(&notice.ticket.qualified()) else {
                return Ok(());
            };
            if episode.sequence == notice.sequence
                && episode.notification == NotificationState::Attempting
            {
                episode.notification = outcome.into();
                self.persist_pool_json(&ledger, &self.directory.join(LEDGER_FILE))?;
            }
            Ok(())
        })
    }
}
