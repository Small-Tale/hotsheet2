//! Per-store live state for the glance surfaces (HS2-JTTQMY, `docs/32-notifier-plugins.md`
//! §32.8.3): standby, the project and grid sidebars, the stats Right now section, and the
//! away digest all bind to one server-owned snapshot per hosted store.
//!
//! The state word comes from the notification router's claim tracker
//! ([`crate::project_activity::ProjectActivity::live`]), so clients see the states that
//! notifications use, plus **Waiting on you**. The rest is read from the store's index and
//! its metrics usage JSONL. Rates ship as timestamps, per-minute buckets and 10-second buckets
//! for the sidebar AI graph (HS2-2W0XBE), so clients
//! compute ages and decaying rates locally without asking again; only the rolling 24-hour
//! peaks (HS2-7CS5A4) the gauges scale to are computed here and persisted per store.
//!
//! A snapshot is rebuilt when something that feeds it happens (a ticket write, activity, a
//! usage record, a halt, a tracker deadline), and on the router's minute timer so a quiet
//! store's rates decay (HS2-MHW3SX). It is pushed as one `live_state` change event only when
//! it changed. Rebuilds are coalesced per store. No client polls.
//!
//! Main CI status (HS2-M8HHEA) is the newest run a linked checkout reported to
//! [`crate::ci_status`]; a report touches the linked stores, so it is pushed like any change.
//!
//! The inputs that only live in memory (the tracker, progress fingerprints, and the revision) are kept in the store's machine-local live-state record
//! ([`crate::live_record`]) and restored when the store is seeded (HS2-MHW3SX).

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::{Path as RoutePath, State};
use hotsheet_model::Status;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::ops::TicketQuery;
use hotsheet_ticketing::wire::TicketRow;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::AppState;
use crate::api_error::ApiError;
use crate::events::ChangeEvent;
use crate::live_record::{LiveRecord, RECORD_VERSION};
use crate::project_activity::{ActivityWord, LiveActivity, PromptKind, UPDATED_WINDOW};

/// The change-event kind that carries a [`LiveStoreState`].
pub const LIVE_STATE_KIND: &str = "live_state";

/// Tokens per minute average over this many whole minutes, ending with the current one.
pub const TOKEN_WINDOW_MINUTES: i64 = 5;

/// Peaks are the maximum over this many whole UTC hours, the current one included: a rolling
/// 24-hour peak (HS2-7CS5A4; it was 30 days).
pub const PEAK_HOURS: i64 = 24;

/// Hourly token buckets the snapshot carries, the current hour included (HS2-TRZGT3).
pub const TOKEN_HOURS: i64 = 12;

/// HS2-G3FYYM: how far back the snapshot's `minutes` and `buckets` reach, the current minute
/// included. The sidebar AI graph spans six minutes and plots a trailing 60 s sum at each bucket
/// boundary, one boundary beyond its left edge, so it needs eight minutes of history; the rate
/// still averages only the last [`TOKEN_WINDOW_MINUTES`].
pub const TOKEN_HISTORY_MINUTES: i64 = 8;

/// HS2-2W0XBE: the fixed wall-clock bucket size of the AI graph's fine token series.
pub const TOKEN_BUCKET_MS: i64 = 10_000;

/// Waiting tickets listed by slug; `count` still counts every one.
const WAITING_LIMIT: usize = 20;

/// Progress times sent for "tickets updated per hour"; the newest are kept.
const UPDATED_LIMIT: usize = 2000;

/// Bursts of changes within this window share one rebuild.
const COALESCE: std::time::Duration = std::time::Duration::from_millis(250);

/// A last-progress move smaller than this alone does not push a new snapshot, so a
/// streaming session does not flood the change ring; ages are shown in minutes.
const PROGRESS_GRANULARITY_MS: i64 = 15_000;

/// The store's one word for glance surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveWord {
    Active,
    Stopped,
    MayBeStuck,
    Stalled,
    Halted,
    WaitingOnYou,
}

impl From<ActivityWord> for LiveWord {
    fn from(word: ActivityWord) -> Self {
        match word {
            ActivityWord::Active => LiveWord::Active,
            ActivityWord::Stopped => LiveWord::Stopped,
            ActivityWord::MayBeStuck => LiveWord::MayBeStuck,
            ActivityWord::Stalled => LiveWord::Stalled,
            ActivityWord::Halted => LiveWord::Halted,
        }
    }
}

/// The combined word: problems first, then Waiting on you, then the activity word.
pub fn combined_word(activity: ActivityWord, waiting: usize) -> LiveWord {
    match activity {
        ActivityWord::Halted | ActivityWord::Stalled | ActivityWord::MayBeStuck => activity.into(),
        _ if waiting > 0 => LiveWord::WaitingOnYou,
        other => other.into(),
    }
}

/// One hosted store's live snapshot. Times are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveStoreState {
    /// The store's URL id, as in every change event's `store`.
    pub store: String,
    /// The store's stable identity (`hotsheet-store.json` `instanceId`), the same in every clone of
    /// a Git store, so a client counts one store hosted on two machines once (HS2-23AEMM).
    /// Legacy metadata without one omits it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    pub root: String,
    /// Display name: the first linked checkout's alias, else the store folder.
    pub name: String,
    /// Registered checkouts linked to this store (client project ids).
    pub checkouts: Vec<String>,
    /// When this server started; with `revision`, orders snapshots across restarts.
    pub epoch_ms: i64,
    /// Increases with every pushed change of this store's snapshot.
    pub revision: u64,
    pub state: LiveWord,
    pub activity: LiveActivityFacts,
    pub claims: Vec<LiveClaim>,
    pub workers: LiveWorkers,
    pub waiting: LiveWaiting,
    pub rates: LiveRates,
    /// The newest shown CI run reported by a linked checkout, or `unavailable` (HS2-M8HHEA).
    #[serde(default = "crate::ci_status::LiveCi::unavailable")]
    pub ci: crate::ci_status::LiveCi,
    /// HS2-D3JJ49: every shown run of the linked checkouts, the newest per branch and
    /// workflow, newest first. Runs that cannot be verified are left out.
    #[serde(default)]
    pub ci_runs: Vec<crate::ci_status::LiveCi>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveActivityFacts {
    /// The claim tracker's word alone (no Waiting on you).
    pub word: LiveWord,
    pub active_since_ms: Option<i64>,
    pub stopped_at_ms: Option<i64>,
    /// The idle detector's progress: activity, turns, and ticket writes, not renewals.
    pub last_progress_ms: Option<i64>,
    /// When the store will read May be stuck without further progress.
    pub idle_deadline_ms: Option<i64>,
    pub stalled: Vec<LiveStalledClaim>,
    pub halted: Vec<LiveHalt>,
    /// Why held claims are not moving, as the tools report it (HS2-EGKKA0): usage-limit
    /// pauses first, then terminal prompts, each oldest first.
    pub causes: Vec<LiveCause>,
}

/// A stuck cause's kind (HS2-EGKKA0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveCauseKind {
    /// A halted session's tool reported a usage or rate limit.
    UsageLimit,
    /// A session waits at a terminal prompt for the user.
    AwaitingInput,
}

/// Which terminal prompt an `awaiting_input` cause waits at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LivePrompt {
    Permission,
    Question,
}

/// One stuck cause of a worker holding a live claim in this store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveCause {
    pub kind: LiveCauseKind,
    pub worker: String,
    /// The Hot Sheet terminal the session runs in, for a direct link; `null` when unknown.
    pub terminal: Option<String>,
    /// When the halt was reported or the prompt appeared.
    pub since_ms: i64,
    /// `usage_limit`: when the tool said the limit resets. `null` means the tool did not
    /// state a reset time that needs no time-zone guess, so it is unknown. Always `null` for
    /// `awaiting_input`.
    pub resets_at_ms: Option<i64>,
    /// `awaiting_input`: the prompt; `null` for `usage_limit`.
    pub prompt: Option<LivePrompt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveStalledClaim {
    pub slug: String,
    pub worker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveHalt {
    pub worker: String,
    pub message: String,
    pub at_ms: i64,
}

/// A live claim; the ETA overrun is `now - eta_at_ms` when positive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveClaim {
    pub ticket: String,
    pub slug: String,
    pub title: String,
    pub worker: String,
    pub phase: Option<String>,
    pub claimed_at_ms: Option<i64>,
    pub lease_expires_at_ms: i64,
    pub eta_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveWorkers {
    /// Distinct workers holding a live claim.
    pub live: usize,
    /// The coordination worker plan's live worker sessions plus the live claimants, when a linked
    /// checkout's pool plans workers for this store (HS2-BHPPAS); otherwise the distinct workers
    /// that held a claim in the current (or stalled) active period.
    pub expected: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveWaiting {
    pub count: usize,
    pub tickets: Vec<LiveWaitingTicket>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveWaitingTicket {
    pub ticket: String,
    pub slug: String,
    pub title: String,
    /// Always `feedback`: an open feedback request on a Started ticket (HS2-JGW031).
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveRates {
    pub tokens: LiveTokenRate,
    pub tickets_updated: LiveUpdatedRate,
}

/// Fresh tokens per minute (cache reads excluded, HS2-ZBP3G1) = the sum of `minutes` whose start lies in the last
/// `window_minutes` whole minutes (the current one included), divided by `window_minutes`. `minutes` itself reaches
/// [`TOKEN_HISTORY_MINUTES`] back for the sidebar AI graph (HS2-G3FYYM).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveTokenRate {
    pub window_minutes: i64,
    pub minutes: Vec<LiveTokenMinute>,
    /// The highest tokens per minute in the last 24 hours (HS2-7CS5A4).
    pub peak_per_minute: f64,
    /// Tokens per whole UTC hour for the last [`TOKEN_HOURS`] hours, the current one last and
    /// included, zeros kept (HS2-TRZGT3): the Stats projects sparkline.
    #[serde(default)]
    pub hours: Vec<LiveTokenHour>,
    /// HS2-2W0XBE: the fine buckets' size, [`TOKEN_BUCKET_MS`]; 0 from an older server.
    #[serde(default)]
    pub bucket_ms: i64,
    /// HS2-2W0XBE: fresh tokens per fixed `bucket_ms` wall-clock bucket for the last
    /// [`TOKEN_HISTORY_MINUTES`], oldest first, empty buckets left out. The current, partial bucket
    /// is included; the graph draws only complete ones.
    #[serde(default)]
    pub buckets: Vec<LiveTokenBucket>,
}

/// One fine bucket's fresh tokens (HS2-2W0XBE), starting at `start_ms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTokenBucket {
    pub start_ms: i64,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTokenMinute {
    pub start_ms: i64,
    pub tokens: u64,
}

/// One hour's fresh tokens (cache reads excluded, HS2-ZBP3G1), starting at `start_ms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTokenHour {
    pub start_ms: i64,
    pub tokens: u64,
}

/// Tickets updated per hour = the entries of `at_ms` newer than `window_minutes` ago.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveUpdatedRate {
    pub window_minutes: i64,
    /// One time per ticket (its last progress write), oldest first.
    pub at_ms: Vec<i64>,
    /// The most distinct tickets updated in any hour of the last 24 hours (HS2-7CS5A4).
    pub peak_per_hour: u64,
}

/// `GET /live-state`.
#[derive(Debug, Clone, Serialize)]
pub struct LiveStateList {
    pub epoch_ms: i64,
    pub stores: Vec<LiveStoreState>,
}

/// Server-wide live-state registry, one entry per store.
#[derive(Clone)]
pub(crate) struct LiveStates {
    /// This server's start, raised above any restored record's epoch (HS2-MHW3SX).
    epoch_ms: Arc<AtomicI64>,
    stores: Arc<Mutex<HashMap<String, StoreLive>>>,
    /// Serializes rebuilds so revisions follow build order.
    building: Arc<Mutex<()>>,
}

impl Default for LiveStates {
    fn default() -> Self {
        LiveStates {
            epoch_ms: Arc::new(AtomicI64::new(unix_ms(OffsetDateTime::now_utc()))),
            stores: Arc::default(),
            building: Arc::default(),
        }
    }
}

#[derive(Default)]
struct StoreLive {
    revision: u64,
    /// The last pushed snapshot with `revision` zeroed.
    last: Option<LiveStoreState>,
    pending: bool,
    usage: UsageTail,
    peaks: Option<PeakBook>,
    /// The persisted record was restored into this entry (HS2-MHW3SX).
    restored: bool,
    /// The last record written, with `saved_at_ms` zeroed, so an unchanged one is not
    /// rewritten.
    saved: Option<LiveRecord>,
}

impl LiveStates {
    fn epoch(&self) -> i64 {
        self.epoch_ms.load(Ordering::SeqCst)
    }
}

/// Restore `store`'s persisted revision and epoch floor (HS2-MHW3SX). Runs once
/// per store when the tracker is seeded; revisions continue above the record's, and this
/// server's epoch is raised above the record's so snapshots order after the old server's even
/// if the clock stepped back.
pub(crate) fn restore(state: &AppState, store: &str, record: Option<&LiveRecord>) {
    let mut stores = state.live_states.stores.lock_or_recover();
    let entry = stores.entry(store.to_string()).or_default();
    if entry.restored {
        return;
    }
    entry.restored = true;
    let Some(record) = record else {
        return;
    };
    entry.revision = entry.revision.max(record.revision);
    let epoch = state.live_states.epoch();
    if record.epoch_ms >= epoch {
        state
            .live_states
            .epoch_ms
            .fetch_max(record.epoch_ms + 1, Ordering::SeqCst);
    }
}

/// Rebuild every hosted store's snapshot and push the ones that changed (HS2-MHW3SX). The
/// notification router's minute timer calls it, so rates decay on a quiet store.
pub fn refresh_all(state: &AppState) {
    refresh_all_at(state, OffsetDateTime::now_utc());
}

/// [`refresh_all`] at a given clock (tests).
pub fn refresh_all_at(state: &AppState, now: OffsetDateTime) {
    let mut ids: Vec<String> = state
        .host
        .locations()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    ids.sort();
    for id in ids {
        refresh_at(state, &id, now);
    }
}

fn unix_ms(at: OffsetDateTime) -> i64 {
    (at.unix_timestamp_nanos() / 1_000_000) as i64
}

fn instant(text: Option<&str>) -> Option<OffsetDateTime> {
    text.and_then(|at| hotsheet_model::Timestamp::new(at).instant())
}

/// Something that feeds `store`'s snapshot changed: rebuild it soon and push it if it
/// differs. Bursts share one rebuild. Outside a runtime (synchronous tests) it rebuilds now.
pub(crate) fn touch(state: &AppState, store: &str) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        refresh(state, store);
        return;
    };
    {
        let mut stores = state.live_states.stores.lock_or_recover();
        let entry = stores.entry(store.to_string()).or_default();
        if entry.pending {
            return;
        }
        entry.pending = true;
    }
    let state = state.clone();
    let store = store.to_string();
    runtime.spawn(async move {
        tokio::time::sleep(COALESCE).await;
        let refreshed = tokio::task::spawn_blocking(move || {
            refresh(&state, &store);
        })
        .await;
        // HS2-536K1P: a refresh that panicked leaves the snapshot stale; report it.
        if let Err(error) = refreshed {
            tracing::warn!(%error, "live state refresh did not finish");
        }
    });
}

/// Rebuild `store`'s snapshot now and push it when it changed. Returns the current
/// snapshot, or `None` when the store is not hosted.
pub fn refresh(state: &AppState, store: &str) -> Option<LiveStoreState> {
    refresh_at(state, store, OffsetDateTime::now_utc())
}

/// [`refresh`] at a given clock (tests).
pub fn refresh_at(state: &AppState, store: &str, now: OffsetDateTime) -> Option<LiveStoreState> {
    let _building = state.live_states.building.lock_or_recover();
    if let Some(entry) = state.live_states.stores.lock_or_recover().get_mut(store) {
        entry.pending = false;
    }
    let mut snapshot = build(state, store, now)?;
    let changed = {
        let mut stores = state.live_states.stores.lock_or_recover();
        let entry = stores.entry(store.to_string()).or_default();
        let changed = entry
            .last
            .as_ref()
            .is_none_or(|last| materially_changed(last, &snapshot));
        if changed {
            entry.revision += 1;
            entry.last = Some(snapshot.clone());
        }
        snapshot.revision = entry.revision;
        if !changed {
            // Report the pushed snapshot so a read never shows what no event carried.
            if let Some(last) = &entry.last {
                let mut pushed = last.clone();
                pushed.revision = entry.revision;
                snapshot = pushed;
            }
        }
        changed
    };
    persist(state, store, now);
    // The Stats overnight timeline's persisted transitions (HS2-9AN4DN).
    crate::live_history::observe(state, &snapshot, unix_ms(now));
    if changed {
        state.emit(ChangeEvent {
            cursor: None,
            store: store.to_string(),
            kind: LIVE_STATE_KIND.into(),
            id: store.to_string(),
            slug: String::new(),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            live: Some(Box::new(snapshot.clone())),
            milestone: None,
        });
    }
    Some(snapshot)
}

/// Write `store`'s live-state record when its content changed (HS2-MHW3SX).
fn persist(state: &AppState, store: &str, now: OffsetDateTime) {
    let Some(entry) = state.host.get(store) else {
        return;
    };
    let (activity, fingerprints) = crate::notification_router::persisted_inputs(state, store, now);
    let record = {
        let mut stores = state.live_states.stores.lock_or_recover();
        let live = stores.entry(store.to_string()).or_default();
        let mut record = LiveRecord {
            version: RECORD_VERSION,
            saved_at_ms: 0,
            epoch_ms: state.live_states.epoch(),
            revision: live.revision,
            activity,
            fingerprints,
        };
        record.cap_fingerprints();
        if live.saved.as_ref() == Some(&record) {
            return;
        }
        record
    };
    // Rebuilds are serialized, so no other write of this record runs meanwhile.
    if record.save(&entry.store, unix_ms(now)) {
        let mut stores = state.live_states.stores.lock_or_recover();
        stores.entry(store.to_string()).or_default().saved = Some(record);
    }
}

/// Whether `next` differs from `last` enough to push. Last progress and the idle deadline
/// it moves count only when they shift by [`PROGRESS_GRANULARITY_MS`] or appear/vanish.
fn materially_changed(last: &LiveStoreState, next: &LiveStoreState) -> bool {
    let near = |a: Option<i64>, b: Option<i64>| match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() < PROGRESS_GRANULARITY_MS,
        (None, None) => true,
        _ => false,
    };
    if !near(
        last.activity.last_progress_ms,
        next.activity.last_progress_ms,
    ) || !near(
        last.activity.idle_deadline_ms,
        next.activity.idle_deadline_ms,
    ) {
        return true;
    }
    let mut normalized = next.clone();
    normalized.revision = last.revision;
    normalized.activity.last_progress_ms = last.activity.last_progress_ms;
    normalized.activity.idle_deadline_ms = last.activity.idle_deadline_ms;
    normalized != *last
}

/// Every hosted store's current snapshot, by store id.
pub fn snapshot_all(state: &AppState) -> LiveStateList {
    let mut ids: Vec<String> = state
        .host
        .locations()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    ids.sort();
    let stores = ids.iter().filter_map(|id| refresh(state, id)).collect();
    LiveStateList {
        epoch_ms: state.live_states.epoch(),
        stores,
    }
}

/// Every hosted store's last pushed snapshot, by store id, without rebuilding any of them
/// (HS2-MZM988). [`snapshot_all`] rebuilds and may push; a reader that only mirrors what clients
/// already received, like the macOS screen saver's snapshot file, must not cause events. A store
/// that has not been built yet is left out.
pub fn current_all(state: &AppState) -> LiveStateList {
    let mut ids: Vec<String> = state
        .host
        .locations()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    ids.sort();
    let stores = {
        let entries = state.live_states.stores.lock_or_recover();
        ids.iter()
            .filter_map(|id| {
                let entry = entries.get(id)?;
                let mut pushed = entry.last.clone()?;
                pushed.revision = entry.revision;
                Some(pushed)
            })
            .collect()
    };
    LiveStateList {
        epoch_ms: state.live_states.epoch(),
        stores,
    }
}

fn build(state: &AppState, store: &str, now: OffsetDateTime) -> Option<LiveStoreState> {
    let entry = state.host.get(store)?;
    let activity = crate::notification_router::live_activity(state, store, now);
    let query = |q: TicketQuery| -> Vec<TicketRow> {
        entry
            .index
            .with_lock(|index| index.query(&q))
            .unwrap_or_else(|error| {
                tracing::warn!(store, %error, "live state could not read the index");
                Vec::new()
            })
    };
    let claims = live_claims(
        query(TicketQuery {
            claimed: Some(true),
            ..TicketQuery::default()
        }),
        now,
    );
    // Needs you counts only Started tickets waiting on a feedback answer (HS2-JGW031): a review
    // request or a feedback prompt on a ticket outside the Started column is not live work.
    let waiting_rows = query(TicketQuery {
        status: Some(Status::Started),
        needs_review: Some(true),
        ..TicketQuery::default()
    });
    let waiting = waiting_of(&waiting_rows);
    let (checkouts, name) = crate::notification_router::store_identity(state, store);
    let (ci, ci_runs) = state.ci_reports.live(state.machine_home(), &checkouts);
    let mut stores = state.live_states.stores.lock_or_recover();
    let live = stores.entry(store.to_string()).or_default();
    let tokens = token_rate(live, &entry.store, now);
    let updated = updated_rate(live, &entry.store, &activity, now);
    let live_workers: std::collections::BTreeSet<String> =
        claims.iter().map(|c| c.worker.clone()).collect();
    let workers_live = live_workers.len();
    drop(stores);
    // A coordination worker plan for this store sets who is expected (HS2-BHPPAS); without one,
    // the workers of the current or stalled period do.
    let checkout_roots: Vec<PathBuf> =
        crate::notification_router::linked(state, entry.store.root())
            .into_iter()
            .map(|checkout| PathBuf::from(checkout.root))
            .collect();
    let workers_expected = match crate::live_worker_plan::planned_workers(
        &checkout_roots,
        entry.store.root(),
        now.unix_timestamp(),
    ) {
        Some(plan) => plan.union(&live_workers).count(),
        None => activity.expected_workers.max(workers_live),
    };
    Some(LiveStoreState {
        store: store.to_string(),
        instance_id: entry.instance_id.clone(),
        root: entry.store.root().display().to_string(),
        name,
        checkouts,
        epoch_ms: state.live_states.epoch(),
        revision: 0,
        state: combined_word(activity.word, waiting.count),
        activity: facts(&activity),
        workers: LiveWorkers {
            live: workers_live,
            expected: workers_expected,
        },
        claims,
        waiting,
        rates: LiveRates {
            tokens,
            tickets_updated: updated,
        },
        ci,
        ci_runs,
    })
}

fn facts(activity: &LiveActivity) -> LiveActivityFacts {
    LiveActivityFacts {
        word: activity.word.into(),
        active_since_ms: activity.active_since.map(unix_ms),
        stopped_at_ms: activity.stopped_at.map(unix_ms),
        last_progress_ms: activity.last_progress.map(unix_ms),
        idle_deadline_ms: activity.idle_deadline.map(unix_ms),
        stalled: activity
            .stalled
            .iter()
            .map(|(slug, worker)| LiveStalledClaim {
                slug: slug.clone(),
                worker: worker.clone(),
            })
            .collect(),
        halted: activity
            .halted
            .iter()
            .map(|halt| LiveHalt {
                worker: halt.worker.clone(),
                message: halt.message.clone(),
                at_ms: unix_ms(halt.at),
            })
            .collect(),
        causes: causes(activity),
    }
}

/// The snapshot's stuck causes (HS2-EGKKA0): usage-limit halts, then terminal prompts.
pub fn causes(activity: &LiveActivity) -> Vec<LiveCause> {
    let mut limits: Vec<LiveCause> = activity
        .halted
        .iter()
        .filter(|halt| halt.detail.usage_limit)
        .map(|halt| LiveCause {
            kind: LiveCauseKind::UsageLimit,
            worker: halt.worker.clone(),
            terminal: halt.detail.terminal.clone(),
            since_ms: unix_ms(halt.at),
            resets_at_ms: halt.detail.resets_at.map(unix_ms),
            prompt: None,
        })
        .collect();
    limits.sort_by(|a, b| (a.since_ms, &a.worker).cmp(&(b.since_ms, &b.worker)));
    limits.extend(activity.prompts.iter().map(|prompt| LiveCause {
        kind: LiveCauseKind::AwaitingInput,
        worker: prompt.worker.clone(),
        terminal: Some(prompt.terminal.clone()),
        since_ms: unix_ms(prompt.since),
        resets_at_ms: None,
        prompt: Some(match prompt.kind {
            PromptKind::Permission => LivePrompt::Permission,
            PromptKind::Question => LivePrompt::Question,
        }),
    }));
    limits
}

/// Rows with an unexpired lease, oldest claim first.
pub fn live_claims(rows: Vec<TicketRow>, now: OffsetDateTime) -> Vec<LiveClaim> {
    let mut claims: Vec<LiveClaim> = rows
        .into_iter()
        .filter_map(|row| {
            let worker = row.claimed_by?;
            let expires = instant(row.claim_lease_expires_at.as_deref())?;
            (expires > now).then(|| LiveClaim {
                ticket: row.id,
                slug: row.slug,
                title: row.title,
                worker,
                phase: row.started_phase,
                claimed_at_ms: instant(row.claim_started_at.as_deref()).map(unix_ms),
                lease_expires_at_ms: unix_ms(expires),
                eta_at_ms: instant(row.claim_eta_at.as_deref()).map(unix_ms),
            })
        })
        .collect();
    claims.sort_by(|a, b| (a.claimed_at_ms, &a.slug).cmp(&(b.claimed_at_ms, &b.slug)));
    claims
}

/// Started tickets blocked on a feedback answer, by slug (HS2-JGW031). Review requests and
/// tickets outside the Started column never count.
pub fn waiting_of(rows: &[TicketRow]) -> LiveWaiting {
    let mut tickets: Vec<LiveWaitingTicket> = rows
        .iter()
        .filter(|row| row.feedback_needed && row.status.as_deref() == Some("started"))
        .map(|row| LiveWaitingTicket {
            ticket: row.id.clone(),
            slug: row.slug.clone(),
            title: row.title.clone(),
            reason: "feedback".into(),
        })
        .collect();
    tickets.sort_by(|a, b| a.slug.cmp(&b.slug));
    let count = tickets.len();
    tickets.truncate(WAITING_LIMIT);
    LiveWaiting { count, tickets }
}

// ---- rates and peaks -----------------------------------------------------------------

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;

fn minute_of(ms: i64) -> i64 {
    ms.div_euclid(MINUTE_MS) * MINUTE_MS
}

fn bucket_of(ms: i64) -> i64 {
    ms.div_euclid(TOKEN_BUCKET_MS) * TOKEN_BUCKET_MS
}

fn hour_of(ms: i64) -> i64 {
    ms.div_euclid(HOUR_MS) * HOUR_MS
}

fn day_of(ms: i64) -> String {
    let at = OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000))
        .unwrap_or(OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}-{:02}-{:02}",
        at.year(),
        u8::from(at.month()),
        at.day()
    )
}

/// Tokens per minute for the window ending with the minute that starts at `end`.
fn window_rate(minutes: &BTreeMap<i64, u64>, end: i64) -> f64 {
    let start = end - (TOKEN_WINDOW_MINUTES - 1) * MINUTE_MS;
    let total: u64 = minutes.range(start..=end).map(|(_, tokens)| *tokens).sum();
    total as f64 / TOKEN_WINDOW_MINUTES as f64
}

fn token_rate(live: &mut StoreLive, store: &FsStore, now: OffsetDateTime) -> LiveTokenRate {
    let now_ms = unix_ms(now);
    let book = live.peaks.get_or_insert_with(|| PeakBook::load(store));
    let added = live.usage.ingest(store, now_ms);
    let mut raised = false;
    // A new minute raises every window that ends in it or in the next window-1 minutes.
    let mut ends: Vec<i64> = added
        .iter()
        .flat_map(|minute| (0..TOKEN_WINDOW_MINUTES).map(move |k| minute + k * MINUTE_MS))
        .collect();
    ends.sort_unstable();
    ends.dedup();
    for end in ends {
        let rate = window_rate(&live.usage.minutes, end);
        raised |= book.raise_tokens(hour_of(end), rate);
    }
    live.usage.prune(now_ms);
    let current_hour = hour_of(now_ms);
    if raised {
        book.save(store, current_hour);
    }
    let current = minute_of(now_ms);
    // HS2-G3FYYM: the graph's whole span plus its margin, not only the rate's window.
    let first = current - (TOKEN_HISTORY_MINUTES - 1) * MINUTE_MS;
    LiveTokenRate {
        window_minutes: TOKEN_WINDOW_MINUTES,
        minutes: live
            .usage
            .minutes
            .range(first..)
            .map(|(start, tokens)| LiveTokenMinute {
                start_ms: *start,
                tokens: *tokens,
            })
            .collect(),
        peak_per_minute: book.peak_tokens(current_hour),
        hours: token_hours(&live.usage.minutes, current_hour),
        bucket_ms: TOKEN_BUCKET_MS,
        buckets: live
            .usage
            .buckets
            .range(first..)
            .map(|(start, tokens)| LiveTokenBucket {
                start_ms: *start,
                tokens: *tokens,
            })
            .collect(),
    }
}

/// [`TOKEN_HOURS`] dense hourly buckets ending with the hour that starts at `current_hour`.
fn token_hours(minutes: &BTreeMap<i64, u64>, current_hour: i64) -> Vec<LiveTokenHour> {
    (0..TOKEN_HOURS)
        .rev()
        .map(|back| {
            let start_ms = current_hour - back * HOUR_MS;
            let tokens = minutes
                .range(start_ms..start_ms + HOUR_MS)
                .map(|(_, tokens)| *tokens)
                .sum();
            LiveTokenHour { start_ms, tokens }
        })
        .collect()
}

fn updated_rate(
    live: &mut StoreLive,
    store: &FsStore,
    activity: &LiveActivity,
    now: OffsetDateTime,
) -> LiveUpdatedRate {
    let current_hour = hour_of(unix_ms(now));
    let mut at_ms: Vec<i64> = activity.updated.iter().copied().map(unix_ms).collect();
    let count = at_ms.len() as u64;
    let book = live.peaks.get_or_insert_with(|| PeakBook::load(store));
    if book.raise_tickets(current_hour, count) {
        book.save(store, current_hour);
    }
    if at_ms.len() > UPDATED_LIMIT {
        at_ms.drain(..at_ms.len() - UPDATED_LIMIT);
    }
    LiveUpdatedRate {
        window_minutes: UPDATED_WINDOW.whole_minutes(),
        at_ms,
        peak_per_hour: book.peak_tickets(current_hour),
    }
}

/// Incremental reader of the store's raw usage JSONL (`metrics/raw/<day>.jsonl`).
#[derive(Default)]
struct UsageTail {
    /// Bytes consumed per file, up to its last complete line.
    offsets: HashMap<PathBuf, u64>,
    /// Fresh tokens (`UsageEvent::fresh_tokens`, HS2-ZBP3G1) per minute start, kept for two days.
    minutes: BTreeMap<i64, u64>,
    /// HS2-2W0XBE: the same fresh tokens per [`TOKEN_BUCKET_MS`] bucket start, kept for
    /// [`TOKEN_HISTORY_MINUTES`] plus a margin.
    buckets: BTreeMap<i64, u64>,
    /// The recorded cost per minute start, and the tokens of events recorded without one (an
    /// unpriced model), kept like `minutes` (HS2-9V4CGN).
    costs: BTreeMap<i64, MinuteCost>,
}

/// One raw usage line: the event plus the Claude repricing categories some older lines carry,
/// whose cache-read count stands in when the event predates `cache_read_tokens` (HS2-ZBP3G1).
#[derive(serde::Deserialize)]
struct RawUsageLine {
    #[serde(flatten)]
    event: hotsheet_ticketing::metrics::UsageEvent,
    #[serde(default)]
    claude_tokens: Option<hotsheet_ticketing::metrics::ClaudeTokenCategories>,
}

/// One minute's recorded cost and the tokens no price covered.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct MinuteCost {
    usd: f64,
    unpriced_tokens: u64,
}

impl UsageTail {
    /// Read lines appended since the last call to today's and yesterday's files. The first
    /// call reads both whole, which backfills the 24-hour peak period. Returns the minutes
    /// that gained tokens.
    fn ingest(&mut self, store: &FsStore, now_ms: i64) -> Vec<i64> {
        let dir = store.root().join("metrics").join("raw");
        let days = [day_of(now_ms - 86_400_000), day_of(now_ms)];
        let mut added = Vec::new();
        for day in days {
            let path = dir.join(format!("{day}.jsonl"));
            let offset = self.offsets.get(&path).copied().unwrap_or(0);
            let Some((text, consumed)) = read_complete_lines(&path, offset) else {
                continue;
            };
            self.offsets.insert(path, offset + consumed);
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                let Ok(RawUsageLine {
                    event,
                    claude_tokens,
                }) = serde_json::from_str::<RawUsageLine>(line)
                else {
                    continue;
                };
                let Some(at) = instant(Some(&event.ts)) else {
                    continue;
                };
                // HS2-ZBP3G1: the rate counts fresh tokens (new input, cache writes, output),
                // not the cached context every request re-reads.
                let tokens =
                    event.fresh_tokens(claude_tokens.map(|categories| categories.cache_read));
                if tokens == 0 {
                    continue;
                }
                let minute = minute_of(unix_ms(at));
                *self.minutes.entry(minute).or_default() += tokens;
                // Only recent buckets are kept; the first call's two-day backfill skips the rest.
                let bucket = bucket_of(unix_ms(at));
                if bucket >= now_ms - BUCKET_RETENTION_MS {
                    *self.buckets.entry(bucket).or_default() += tokens;
                }
                // Usage is priced when it is recorded (`metrics::price_event`); an event still
                // without a cost had no price for its model.
                let cost = self.costs.entry(minute).or_default();
                match event.cost_usd {
                    Some(usd) if usd.is_finite() => cost.usd += usd,
                    _ => cost.unpriced_tokens = cost.unpriced_tokens.saturating_add(tokens),
                }
                added.push(minute);
            }
        }
        added.sort_unstable();
        added.dedup();
        added
    }

    fn prune(&mut self, now_ms: i64) {
        let keep = now_ms - TOKEN_RETENTION_MS;
        self.minutes = self.minutes.split_off(&keep);
        self.buckets = self.buckets.split_off(&(now_ms - BUCKET_RETENTION_MS));
        self.costs = self.costs.split_off(&keep);
        let days = [day_of(now_ms - 86_400_000), day_of(now_ms)];
        self.offsets.retain(|path, _| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| days.iter().any(|day| day == stem))
        });
    }
}

/// The text from `offset` up to the file's last newline, and how many bytes that is.
fn read_complete_lines(path: &Path, offset: u64) -> Option<(String, u64)> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len < offset {
        // Rewritten (for example repriced): it holds nothing new we can place.
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.take(len - offset).read_to_end(&mut bytes).ok()?;
    let end = bytes
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |at| at + 1);
    bytes.truncate(end);
    Some((String::from_utf8_lossy(&bytes).into_owned(), end as u64))
}

/// Per-UTC-hour maxima behind the rolling 24-hour peaks (HS2-7CS5A4), machine-local and
/// gitignored at `metrics/local/live-peaks.json`. A book written before HS2-7CS5A4 kept
/// per-day maxima under `days`; that member is ignored, so its 30-day peaks stop counting.
/// Token peaks are saved as `fresh_tokens_per_minute` (HS2-ZBP3G1); a book's older
/// `tokens_per_minute` counted cache reads, so it is ignored and the first ingest's 24-hour
/// backfill raises the fresh peaks again.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
struct PeakBook {
    /// Keyed by the hour's start (Unix ms).
    #[serde(default)]
    hours: BTreeMap<i64, HourPeak>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct HourPeak {
    #[serde(default, rename = "fresh_tokens_per_minute")]
    tokens_per_minute: f64,
    #[serde(default)]
    tickets_per_hour: u64,
}

impl PeakBook {
    fn path(store: &FsStore) -> PathBuf {
        store
            .root()
            .join("metrics")
            .join("local")
            .join("live-peaks.json")
    }

    fn load(store: &FsStore) -> PeakBook {
        std::fs::read(Self::path(store))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn raise_tokens(&mut self, hour: i64, rate: f64) -> bool {
        let entry = self.hours.entry(hour).or_default();
        if rate > entry.tokens_per_minute {
            entry.tokens_per_minute = rate;
            true
        } else {
            false
        }
    }

    fn raise_tickets(&mut self, hour: i64, count: u64) -> bool {
        let entry = self.hours.entry(hour).or_default();
        if count > entry.tickets_per_hour {
            entry.tickets_per_hour = count;
            true
        } else {
            false
        }
    }

    /// The first hour of the period that ends with the hour starting at `current`.
    fn first_hour(current: i64) -> i64 {
        current - (PEAK_HOURS - 1) * HOUR_MS
    }

    fn in_period(&self, current: i64) -> impl Iterator<Item = &HourPeak> {
        self.hours
            .range(Self::first_hour(current)..=current)
            .map(|(_, peak)| peak)
    }

    fn peak_tokens(&self, current: i64) -> f64 {
        self.in_period(current)
            .map(|hour| hour.tokens_per_minute)
            .fold(0.0, f64::max)
    }

    fn peak_tickets(&self, current: i64) -> u64 {
        self.in_period(current)
            .map(|hour| hour.tickets_per_hour)
            .max()
            .unwrap_or(0)
    }

    /// Drop hours before the period and write atomically. Failures are logged; a peak that
    /// could not be saved is still used until the server restarts.
    fn save(&mut self, store: &FsStore, current: i64) {
        self.hours = self.hours.split_off(&Self::first_hour(current));
        let path = Self::path(store);
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            hotsheet_ticketing::metrics::ensure_gitignored(
                store,
                hotsheet_ticketing::store::METRICS_LOCAL_IGNORE,
            )?;
            let temp = path.with_extension("json.tmp");
            std::fs::write(
                &temp,
                serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
            )?;
            hotsheet_sync::files::replace(&temp, &path)
        };
        if let Err(error) = write() {
            tracing::warn!(path = %path.display(), %error, "could not save live-state peaks");
        }
    }
}

// ---- routes ----------------------------------------------------------------------

/// `GET /live-state` — every hosted store's live snapshot (HS2-JTTQMY).
pub(crate) async fn list_live_states(State(state): State<AppState>) -> Json<LiveStateList> {
    Json(snapshot_all(&state))
}

/// `GET /stores/{store_id}/live-state` — one hosted store's live snapshot.
pub(crate) async fn store_live_state(
    State(state): State<AppState>,
    RoutePath(store_id): RoutePath<String>,
) -> Result<Json<LiveStoreState>, ApiError> {
    refresh(&state, &store_id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found(&store_id))
}

/// How long the per-minute token series is kept (see [`UsageTail::prune`]).
const TOKEN_RETENTION_MS: i64 = 2 * 86_400_000;

/// How long the fine token buckets are kept: the snapshot's history plus two minutes of margin.
const BUCKET_RETENTION_MS: i64 = (TOKEN_HISTORY_MINUTES + 2) * MINUTE_MS;

/// Recorded fresh tokens (cache reads excluded, HS2-ZBP3G1) of one store inside a window (HS2-ZTRF4Q). The standby digest reads
/// it once on exit, so a gap between pushed snapshots longer than the snapshot's five-minute
/// series cannot lose tokens. `complete` is false when the window starts before the retained
/// series, so the sum may be short.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LiveTokenTotal {
    pub store: String,
    pub since_ms: i64,
    pub until_ms: i64,
    pub tokens: u64,
    pub complete: bool,
    /// The recorded cost of those tokens in USD (HS2-9V4CGN). It covers only priced usage, so
    /// read it with `unpriced_tokens`.
    pub cost_usd: f64,
    /// Tokens in the window recorded without a cost because their model has no price.
    pub unpriced_tokens: u64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenWindow {
    since_ms: i64,
    until_ms: Option<i64>,
}

/// `GET /stores/{store_id}/live-tokens?since_ms&until_ms` — one store's recorded tokens in the
/// window, the minute containing `since_ms` included; `until_ms` defaults to now.
pub(crate) async fn store_live_tokens(
    State(state): State<AppState>,
    RoutePath(store_id): RoutePath<String>,
    axum::extract::Query(window): axum::extract::Query<TokenWindow>,
) -> Result<Json<LiveTokenTotal>, ApiError> {
    tokens_between_at(
        &state,
        &store_id,
        window.since_ms,
        window.until_ms,
        OffsetDateTime::now_utc(),
    )
    .map(Json)
    .ok_or_else(|| ApiError::not_found(&store_id))
}

/// [`store_live_tokens`] at a given clock (tests). Refreshing first ingests usage appended since
/// the last snapshot.
pub fn tokens_between_at(
    state: &AppState,
    store: &str,
    since_ms: i64,
    until_ms: Option<i64>,
    now: OffsetDateTime,
) -> Option<LiveTokenTotal> {
    refresh_at(state, store, now)?;
    let now_ms = unix_ms(now);
    let until_ms = until_ms.unwrap_or(now_ms).min(now_ms);
    let stores = state.live_states.stores.lock_or_recover();
    let usage = &stores.get(store)?.usage;
    let first = minute_of(since_ms);
    let (tokens, cost) = if first > until_ms {
        (0, MinuteCost::default())
    } else {
        let tokens = usage
            .minutes
            .range(first..=until_ms)
            .map(|(_, tokens)| *tokens)
            .sum();
        let cost = usage.costs.range(first..=until_ms).fold(
            MinuteCost::default(),
            |total, (_, minute)| MinuteCost {
                usd: total.usd + minute.usd,
                unpriced_tokens: total.unpriced_tokens.saturating_add(minute.unpriced_tokens),
            },
        );
        (tokens, cost)
    };
    Some(LiveTokenTotal {
        store: store.to_string(),
        since_ms,
        until_ms,
        tokens,
        complete: since_ms >= now_ms - TOKEN_RETENTION_MS,
        cost_usd: cost.usd,
        unpriced_tokens: cost.unpriced_tokens,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, slug: &str) -> TicketRow {
        let ticket = hotsheet_model::Ticket::new(
            hotsheet_model::Ulid::from_string("01M6N3H10PF7JHA3VHWS72N5Z1").unwrap(),
            slug,
            format!("Title {slug}"),
            "task",
            hotsheet_model::Timestamp::new("2027-01-15T06:00:00Z"),
            hotsheet_model::Timestamp::new("2027-01-15T06:00:00Z"),
        );
        let mut row = TicketRow::from(&ticket);
        row.id = id.to_string();
        row
    }

    fn at(ms: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).unwrap()
    }

    #[test]
    fn hs2_jttqmy_combined_word_puts_problems_before_waiting_before_activity() {
        assert_eq!(combined_word(ActivityWord::Active, 0), LiveWord::Active);
        assert_eq!(
            combined_word(ActivityWord::Active, 2),
            LiveWord::WaitingOnYou
        );
        assert_eq!(
            combined_word(ActivityWord::Stopped, 1),
            LiveWord::WaitingOnYou
        );
        assert_eq!(combined_word(ActivityWord::Stopped, 0), LiveWord::Stopped);
        for problem in [
            ActivityWord::Halted,
            ActivityWord::Stalled,
            ActivityWord::MayBeStuck,
        ] {
            assert_eq!(combined_word(problem, 5), LiveWord::from(problem));
        }
        assert_eq!(
            serde_json::to_value(LiveWord::WaitingOnYou).unwrap(),
            "waiting_on_you"
        );
        assert_eq!(
            serde_json::to_value(LiveWord::MayBeStuck).unwrap(),
            "may_be_stuck"
        );
    }

    #[test]
    fn hs2_jttqmy_claims_keep_live_leases() {
        let now = at(1_800_000_000_000);
        let mut live = row("a", "HS2-A");
        live.claimed_by = Some("w1".into());
        live.claim_lease_expires_at = Some("2027-01-15T09:00:00Z".into());
        live.claim_started_at = Some("2027-01-15T06:00:00Z".into());
        live.claim_eta_at = Some("2027-01-15T07:00:00Z".into());
        live.started_phase = Some("working".into());
        let mut expired = row("b", "HS2-B");
        expired.claimed_by = Some("w2".into());
        expired.claim_lease_expires_at = Some("2020-01-01T00:00:00Z".into());
        let claims = live_claims(vec![expired, live], now);
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].slug, "HS2-A");
        assert_eq!(claims[0].phase.as_deref(), Some("working"));
        assert_eq!(
            claims[0].eta_at_ms.unwrap() - claims[0].claimed_at_ms.unwrap(),
            3_600_000
        );
    }

    #[test]
    fn hs2_jgw031_waiting_counts_only_started_feedback_and_caps_the_list() {
        let started_feedback = |n: usize| {
            let mut r = row(&format!("r{n:02}"), &format!("HS2-R{n:02}"));
            r.status = Some("started".into());
            r.feedback_needed = true;
            r.needs_review = true;
            r
        };
        let mut rows: Vec<TicketRow> = (0..25).map(started_feedback).collect();
        // A review request alone, and feedback outside the Started column, never count.
        let mut review = row("rv", "HS2-RV");
        review.status = Some("started".into());
        review.needs_review = true;
        let mut not_started = row("ns", "HS2-NS");
        not_started.status = Some("not_started".into());
        not_started.feedback_needed = true;
        let mut backlog = row("bl", "HS2-BL");
        backlog.status = Some("backlog".into());
        backlog.feedback_needed = true;
        rows.extend([review, not_started, backlog]);
        let waiting = waiting_of(&rows);
        assert_eq!(waiting.count, 25);
        assert_eq!(waiting.tickets.len(), WAITING_LIMIT);
        assert_eq!(waiting.tickets[0].slug, "HS2-R00");
        assert!(waiting.tickets.iter().all(|t| t.reason == "feedback"));
        assert_eq!(waiting_of(&[]).count, 0);
    }

    #[test]
    fn hs2_7cs5a4_token_window_rate_and_peak_book_roll_over_twenty_four_hours() {
        let mut minutes = BTreeMap::new();
        minutes.insert(0, 500u64);
        minutes.insert(4 * MINUTE_MS, 500);
        minutes.insert(5 * MINUTE_MS, 1000);
        assert_eq!(window_rate(&minutes, 4 * MINUTE_MS), 200.0);
        // The first minute leaves the window.
        assert_eq!(window_rate(&minutes, 5 * MINUTE_MS), 300.0);
        assert_eq!(window_rate(&minutes, 20 * MINUTE_MS), 0.0);

        assert_eq!(hour_of(HOUR_MS + 59 * MINUTE_MS), HOUR_MS);
        assert_eq!(hour_of(-1), -HOUR_MS);

        let mut book = PeakBook::default();
        let h = |n: i64| n * HOUR_MS;
        assert!(book.raise_tokens(h(100), 50.0));
        assert!(
            !book.raise_tokens(h(100), 40.0),
            "only a higher value raises"
        );
        assert!(book.raise_tokens(h(120), 20.0));
        assert!(book.raise_tickets(h(120), 3));
        assert!(!book.raise_tickets(h(120), 3));
        assert!(book.raise_tickets(h(100), 9));
        // Hour 100 is the first hour of the 24 ending with hour 123, and out of those
        // ending with hour 124: a 30-day-old burst no longer sets the scale (HS2-7CS5A4).
        assert_eq!(PeakBook::first_hour(h(123)), h(100));
        assert_eq!(book.peak_tokens(h(123)), 50.0);
        assert_eq!(book.peak_tickets(h(123)), 9);
        assert_eq!(book.peak_tokens(h(124)), 20.0);
        assert_eq!(book.peak_tickets(h(124)), 3);
        // An hour after the period's end (clock stepped back) does not count yet.
        assert_eq!(book.peak_tokens(h(99)), 0.0);
        // Once the last raised hour leaves the period, the peak is zero again.
        assert_eq!(book.peak_tokens(h(144)), 0.0);
        assert_eq!(book.peak_tickets(h(144)), 0);
    }

    #[test]
    fn hs2_trzgt3_token_hours_are_twelve_dense_buckets_ending_with_the_current_hour() {
        let mut minutes = BTreeMap::new();
        minutes.insert(0, 5u64); // hour 0, outside the window ending with hour 12
        minutes.insert(HOUR_MS, 10); // hour 1, the first in the window
        minutes.insert(HOUR_MS + 59 * MINUTE_MS, 1);
        minutes.insert(12 * HOUR_MS + MINUTE_MS, 7); // the current hour
        let hours = token_hours(&minutes, 12 * HOUR_MS);
        assert_eq!(hours.len(), 12);
        assert_eq!(hours[0].start_ms, HOUR_MS);
        assert_eq!(hours[11].start_ms, 12 * HOUR_MS);
        let tokens: Vec<u64> = hours.iter().map(|hour| hour.tokens).collect();
        assert_eq!(tokens, [11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7]);
        // An hour later the oldest bucket leaves and a new, empty hour starts.
        let next = token_hours(&minutes, 13 * HOUR_MS);
        assert_eq!(next[0].start_ms, 2 * HOUR_MS);
        assert_eq!(next[10].tokens, 7);
        assert_eq!(next[11].tokens, 0);
        // No usage at all is twelve zero hours, not an empty list.
        assert!(
            token_hours(&BTreeMap::new(), 12 * HOUR_MS)
                .iter()
                .all(|hour| hour.tokens == 0)
        );
    }

    #[test]
    fn hs2_7cs5a4_peak_book_saves_only_the_period_and_ignores_a_thirty_day_book() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(
            dir.path().join("demo.hs2"),
            &hotsheet_ticketing::StoreMetadata::new("HS2"),
        )
        .unwrap();
        // A book written before HS2-7CS5A4 holds per-day maxima: it loads as empty.
        let path = PeakBook::path(&store);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"days":{"2026-11-05":{"tokens_per_minute":9000.0,"tickets_per_hour":40}}}"#,
        )
        .unwrap();
        assert_eq!(PeakBook::load(&store), PeakBook::default());
        let mut book = PeakBook::default();
        book.raise_tokens(HOUR_MS, 10.0);
        book.raise_tokens(30 * HOUR_MS, 30.0);
        book.raise_tickets(30 * HOUR_MS, 2);
        book.save(&store, 30 * HOUR_MS);
        let saved = PeakBook::load(&store);
        assert_eq!(
            saved.hours.keys().copied().collect::<Vec<_>>(),
            vec![30 * HOUR_MS],
            "hours before the period are dropped"
        );
        assert_eq!(saved.peak_tokens(30 * HOUR_MS), 30.0);
        assert_eq!(saved.peak_tickets(30 * HOUR_MS), 2);
    }

    #[test]
    fn hs2_zbp3g1_peak_book_ignores_token_peaks_that_counted_cache_reads() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(
            dir.path().join("demo.hs2"),
            &hotsheet_ticketing::StoreMetadata::new("HS2"),
        )
        .unwrap();
        let path = PeakBook::path(&store);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let hour = 30 * HOUR_MS;
        std::fs::write(
            &path,
            format!(
                r#"{{"hours":{{"{hour}":{{"tokens_per_minute":4000000.0,"tickets_per_hour":3}}}}}}"#
            ),
        )
        .unwrap();
        let book = PeakBook::load(&store);
        assert_eq!(
            book.peak_tokens(hour),
            0.0,
            "a processed-token peak no longer counts"
        );
        assert_eq!(book.peak_tickets(hour), 3, "the tickets peak is unchanged");
        let mut book = book;
        book.raise_tokens(hour, 25.0);
        book.save(&store, hour);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("fresh_tokens_per_minute"), "{text}");
        assert_eq!(PeakBook::load(&store).peak_tokens(hour), 25.0);
    }

    #[test]
    fn hs2_zbp3g1_token_rate_counts_fresh_tokens_and_excludes_cache_reads() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(
            dir.path().join("demo.hs2"),
            &hotsheet_ticketing::StoreMetadata::new("HS2"),
        )
        .unwrap();
        let now = at(1_800_000_000_000); // 2027-01-15T08:00:00Z
        let raw = store.root().join("metrics").join("raw");
        std::fs::create_dir_all(&raw).unwrap();
        let lines = [
            // Split recorded on the event: 100 new + 50 cache writes + 9850 reads, 40 out.
            r#"{"ts":"2027-01-15T07:58:10Z","tool":"claude","tokens_in":10000,"cache_read_tokens":9850,"tokens_out":40,"cost_usd":0.01}"#,
            // An older Claude line with the split only in its repricing categories.
            r#"{"ts":"2027-01-15T07:59:00Z","tool":"claude","tokens_in":5000,"tokens_out":10,"claude_tokens":{"uncached_input":20,"cache_read":4900,"cache_write_5m":80,"cache_write_1h":0,"cache_write_unclassified":0,"output":10}}"#,
            // A Codex response: input includes its cached subset.
            r#"{"ts":"2027-01-15T07:59:30Z","tool":"codex","tokens_in":1200,"cache_read_tokens":900,"tokens_out":30}"#,
            // A line with no split reported counts all of its input.
            r#"{"ts":"2027-01-15T08:00:00Z","tool":"opencode","tokens_in":7,"tokens_out":3}"#,
            // Only cache reads: no fresh tokens, so no bucket.
            r#"{"ts":"2027-01-15T08:00:10Z","tool":"claude","tokens_in":800,"cache_read_tokens":800}"#,
        ];
        std::fs::write(
            raw.join(format!("{}.jsonl", day_of(unix_ms(now)))),
            lines.join("\n") + "\n",
        )
        .unwrap();
        let mut live = StoreLive::default();
        let rate = token_rate(&mut live, &store, now);
        let buckets: Vec<u64> = rate.minutes.iter().map(|minute| minute.tokens).collect();
        assert_eq!(buckets, [190, 110 + 330, 10], "per-minute fresh tokens");
        // The rate, its 24-hour peak and the standby window total (`tokens_between_at`) all
        // read these same per-minute buckets.
        assert_eq!(rate.peak_per_minute, 640.0 / 5.0);
    }

    #[test]
    fn hs2_2w0xbe_token_rate_sends_ten_second_buckets_and_eight_minutes_of_history() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(
            dir.path().join("demo.hs2"),
            &hotsheet_ticketing::StoreMetadata::new("HS2"),
        )
        .unwrap();
        let now = at(1_800_000_000_000 + 25_000); // 2027-01-15T08:00:25Z
        let raw = store.root().join("metrics").join("raw");
        std::fs::create_dir_all(&raw).unwrap();
        let line = |ts: &str, tokens: u64| {
            format!(r#"{{"ts":"{ts}","tool":"claude","tokens_in":{tokens},"tokens_out":0}}"#)
        };
        let lines = [
            line("2027-01-15T07:50:00Z", 1), // before the eight-minute history
            line("2027-01-15T07:53:05Z", 2), // the oldest minute the graph needs
            line("2027-01-15T07:59:41Z", 30),
            line("2027-01-15T07:59:49Z", 40),
            line("2027-01-15T07:59:50Z", 50),
            line("2027-01-15T08:00:21Z", 60), // the current, partial bucket
        ];
        std::fs::write(
            raw.join(format!("{}.jsonl", day_of(unix_ms(now)))),
            lines.join("\n") + "\n",
        )
        .unwrap();
        let mut live = StoreLive::default();
        let rate = token_rate(&mut live, &store, now);
        let base = 1_800_000_000_000;
        assert_eq!(rate.bucket_ms, 10_000);
        let buckets: Vec<(i64, u64)> = rate
            .buckets
            .iter()
            .map(|bucket| (bucket.start_ms - base, bucket.tokens))
            .collect();
        assert_eq!(
            buckets,
            [(-420_000, 2), (-20_000, 70), (-10_000, 50), (20_000, 60)],
            "fixed wall-clock 10 s buckets, empty ones left out"
        );
        let minutes: Vec<(i64, u64)> = rate
            .minutes
            .iter()
            .map(|minute| (minute.start_ms - base, minute.tokens))
            .collect();
        assert_eq!(
            minutes,
            [(-7 * MINUTE_MS, 2), (-MINUTE_MS, 120), (0, 60)],
            "eight minutes of history, more than the five-minute rate window"
        );
        // The rate still averages only the last five minutes.
        assert_eq!(rate.window_minutes, TOKEN_WINDOW_MINUTES);
        // A minute later the oldest minute and its buckets have left the history.
        let rate = token_rate(&mut live, &store, at(base + 25_000 + MINUTE_MS));
        assert_eq!(rate.buckets.first().unwrap().start_ms - base, -20_000);
        assert_eq!(rate.minutes.first().unwrap().start_ms - base, -MINUTE_MS);
    }

    #[test]
    fn hs2_jttqmy_usage_tail_reads_only_appended_complete_lines_and_persists_peaks() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(
            dir.path().join("demo.hs2"),
            &hotsheet_ticketing::StoreMetadata::new("HS2"),
        )
        .unwrap();
        let now = at(1_800_000_000_000); // 2027-01-15T08:00:00Z
        let raw = store.root().join("metrics").join("raw");
        std::fs::create_dir_all(&raw).unwrap();
        let file = raw.join(format!("{}.jsonl", day_of(unix_ms(now))));
        let line = |ts: &str, tokens: u64| {
            format!(r#"{{"ts":"{ts}","tool":"claude","tokens_in":{tokens},"tokens_out":0}}"#)
        };
        std::fs::write(
            &file,
            format!(
                "{}\n{}\n{{\"ts\":\"2027-01-15T07:59:30Z\",\"tool\":\"claude\",\"tokens_in\":7",
                line("2027-01-15T07:58:10Z", 1000),
                line("2027-01-15T07:59:00Z", 1500)
            ),
        )
        .unwrap();
        let mut live = StoreLive::default();
        let rate = token_rate(&mut live, &store, now);
        assert_eq!(rate.window_minutes, 5);
        assert_eq!(
            rate.minutes.iter().map(|m| m.tokens).sum::<u64>(),
            2500,
            "the partial last line waits for its newline"
        );
        assert_eq!(rate.peak_per_minute, 500.0);
        // Finish the partial line and append a new one: only those are read.
        let mut text = std::fs::read_to_string(&file).unwrap();
        text.push_str(",\"tokens_out\":3}\n");
        text.push_str(&line("2027-01-15T08:00:00Z", 2500));
        text.push('\n');
        std::fs::write(&file, text).unwrap();
        let rate = token_rate(&mut live, &store, now);
        assert_eq!(rate.minutes.iter().map(|m| m.tokens).sum::<u64>(), 5010);
        assert_eq!(rate.peak_per_minute, 1002.0);
        // The peak survives a restart through the machine-local book.
        let saved = PeakBook::load(&store);
        assert_eq!(saved.peak_tokens(hour_of(unix_ms(now))), 1002.0);
        let ignore = std::fs::read_to_string(store.root().join(".gitignore")).unwrap();
        assert!(ignore.lines().any(|l| l.trim() == "metrics/local/"));
        // Ten minutes later the window is empty but the peak stays.
        let later = at(1_800_000_000_000 + 10 * MINUTE_MS);
        let rate = token_rate(&mut live, &store, later);
        assert!(rate.minutes.is_empty());
        assert_eq!(rate.peak_per_minute, 1002.0);
        // Twelve dense hourly buckets end with the current hour (HS2-TRZGT3): 07:00 holds the
        // 07:58 and 07:59 lines, 08:00 the 08:00 line, and the ten hours before are zero.
        assert_eq!(rate.hours.len(), TOKEN_HOURS as usize);
        assert_eq!(
            rate.hours.last().unwrap().start_ms,
            hour_of(unix_ms(now)),
            "the current hour is last"
        );
        let tokens: Vec<u64> = rate.hours.iter().map(|hour| hour.tokens).collect();
        assert_eq!(tokens[..10], [0; 10]);
        assert_eq!(tokens[10..], [1000 + 1500 + 7 + 3, 2500]);
        // 23 hours on it still sets the scale; a day later it no longer does (HS2-7CS5A4).
        let rate = token_rate(&mut live, &store, at(1_800_000_000_000 + 23 * HOUR_MS));
        assert_eq!(rate.peak_per_minute, 1002.0);
        let rate = token_rate(&mut live, &store, at(1_800_000_000_000 + 24 * HOUR_MS));
        assert_eq!(rate.peak_per_minute, 0.0);
        // Without a book, a fresh server's first ingest reads today's and yesterday's files
        // whole: the backfill.
        std::fs::remove_file(PeakBook::path(&store)).unwrap();
        let rate = token_rate(&mut StoreLive::default(), &store, now);
        assert_eq!(rate.peak_per_minute, 1002.0);
        // A missing raw directory is no usage, not an error.
        let empty = FsStore::init(
            dir.path().join("empty.hs2"),
            &hotsheet_ticketing::StoreMetadata::new("HS2"),
        )
        .unwrap();
        let rate = token_rate(&mut StoreLive::default(), &empty, now);
        assert!(rate.minutes.is_empty());
        assert_eq!(rate.peak_per_minute, 0.0);
    }

    #[test]
    fn hs2_jttqmy_material_change_ignores_small_progress_moves() {
        let base = LiveStoreState {
            store: "s".into(),
            instance_id: None,
            root: "/r".into(),
            name: "n".into(),
            checkouts: Vec::new(),
            epoch_ms: 1,
            revision: 3,
            state: LiveWord::Active,
            activity: LiveActivityFacts {
                word: LiveWord::Active,
                active_since_ms: Some(0),
                stopped_at_ms: None,
                last_progress_ms: Some(100_000),
                idle_deadline_ms: Some(1_900_000),
                stalled: Vec::new(),
                halted: Vec::new(),
                causes: Vec::new(),
            },
            claims: Vec::new(),
            workers: LiveWorkers {
                live: 1,
                expected: 1,
            },
            waiting: LiveWaiting {
                count: 0,
                tickets: Vec::new(),
            },
            rates: LiveRates {
                tokens: LiveTokenRate {
                    window_minutes: 5,
                    minutes: Vec::new(),
                    peak_per_minute: 0.0,
                    hours: Vec::new(),
                    bucket_ms: TOKEN_BUCKET_MS,
                    buckets: Vec::new(),
                },
                tickets_updated: LiveUpdatedRate {
                    window_minutes: 60,
                    at_ms: Vec::new(),
                    peak_per_hour: 0,
                },
            },
            ci: crate::ci_status::LiveCi::unavailable(),
            ci_runs: Vec::new(),
        };
        let mut next = base.clone();
        next.revision = 0;
        assert!(
            !materially_changed(&base, &next),
            "revision alone is no change"
        );
        next.activity.last_progress_ms = Some(110_000);
        next.activity.idle_deadline_ms = Some(1_910_000);
        assert!(
            !materially_changed(&base, &next),
            "a 10 s progress move waits"
        );
        next.activity.last_progress_ms = Some(116_000);
        assert!(materially_changed(&base, &next));
        let mut word = base.clone();
        word.state = LiveWord::MayBeStuck;
        assert!(materially_changed(&base, &word));
        let mut cleared = base.clone();
        cleared.activity.idle_deadline_ms = None;
        assert!(materially_changed(&base, &cleared));
        let mut tokens = base.clone();
        tokens.rates.tokens.minutes.push(LiveTokenMinute {
            start_ms: 0,
            tokens: 1,
        });
        assert!(materially_changed(&base, &tokens));
        // A CI report is pushed (HS2-M8HHEA).
        let mut ci = base.clone();
        ci.ci.status = crate::ci_status::CiStatus::Success;
        assert!(materially_changed(&base, &ci));
        let mut cause = base.clone();
        cause.activity.causes.push(LiveCause {
            kind: LiveCauseKind::AwaitingInput,
            worker: "w".into(),
            terminal: Some("t".into()),
            since_ms: 0,
            resets_at_ms: None,
            prompt: Some(LivePrompt::Question),
        });
        assert!(materially_changed(&base, &cause), "a new cause pushes");
    }

    #[test]
    fn hs2_egkka0_causes_list_usage_limits_then_prompts_and_serialize_unknown_as_null() {
        use crate::project_activity::{HaltDetail, HaltNote, PromptNote};
        let now = at(1_800_000_000_000);
        let mut activity = crate::project_activity::ProjectActivity::default().live("none", now);
        assert!(causes(&activity).is_empty(), "nothing reported");
        let halt = |worker: &str, ms: i64, detail: HaltDetail| HaltNote {
            worker: worker.into(),
            message: "m".into(),
            at: at(ms),
            detail,
        };
        activity.halted = vec![
            halt(
                "w2",
                20,
                HaltDetail {
                    terminal: Some("t2".into()),
                    usage_limit: true,
                    resets_at: None,
                },
            ),
            // An overload halt is no usage-limit cause.
            halt("w3", 5, HaltDetail::default()),
            halt(
                "w1",
                10,
                HaltDetail {
                    terminal: Some("t1".into()),
                    usage_limit: true,
                    resets_at: Some(at(3_600_010)),
                },
            ),
        ];
        activity.prompts = vec![PromptNote {
            worker: "w4".into(),
            terminal: "t4".into(),
            kind: PromptKind::Permission,
            since: at(1),
        }];
        let list = causes(&activity);
        assert_eq!(
            list.iter().map(|c| c.worker.as_str()).collect::<Vec<_>>(),
            ["w1", "w2", "w4"]
        );
        assert_eq!(list[0].resets_at_ms, Some(3_600_010));
        assert_eq!(list[1].resets_at_ms, None);
        assert_eq!(list[2].kind, LiveCauseKind::AwaitingInput);
        let json = serde_json::to_value(&list).unwrap();
        assert_eq!(
            json[0],
            serde_json::json!({"kind":"usage_limit","worker":"w1","terminal":"t1","since_ms":10,
                "resets_at_ms":3_600_010,"prompt":null})
        );
        assert_eq!(json[1]["resets_at_ms"], serde_json::Value::Null, "unknown");
        assert_eq!(json[2]["kind"], "awaiting_input");
        assert_eq!(json[2]["prompt"], "permission");
        assert_eq!(json[2]["terminal"], "t4");
    }
}
