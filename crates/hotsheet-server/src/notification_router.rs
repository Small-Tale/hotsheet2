//! Server side of notifier plugins (HS2-R5HTZN, `docs/32-notifier-plugins.md` §32.8).
//! One task subscribes to the change bus, turns ticket transitions, permission requests,
//! and published notifications into [`Message`]s, and hands each to the dispatcher on a
//! blocking worker. Every writer already publishes on the bus (server routes and the
//! store watcher for CLI or MCP writes), so this needs no hook in any write path.
//!
//! The bus carries ids, not before/after states, so status, feedback, and blocked
//! transitions are found by comparing each changed ticket with a snapshot seeded from the
//! index when the router starts.
//!
//! The claim tracker always runs, rule or not: it is also the source of each store's live
//! state word for clients (HS2-JTTQMY, [`crate::live_state`]). Only its messages are gated
//! on a `project.stopped` rule.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use hotsheet_model::{Ticket, Ulid};
use hotsheet_notify::dispatch::Cooldowns;
use hotsheet_notify::transitions::{Origin, TicketFlags, TicketState, escape, transition_messages};
use hotsheet_notify::{
    DeliveryRecord, Dispatcher, EventKind, Message, NotificationConfig, Notifier, Outcome,
    Registry, Severity, TicketFacts,
};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::checkouts::Checkout;
use hotsheet_ticketing::ops::TicketQuery;
use time::OffsetDateTime;
use tokio::sync::broadcast::error::RecvError;

use crate::AppState;
use crate::events::ChangeEvent;
use crate::live_record::{FingerprintRecord, LiveRecord};
use crate::project_activity::{
    ActivityRecord, ClaimObservation, LiveActivity, ProjectActivity, SeedClaim, StopReason,
    StopReport, UPDATED_WINDOW,
};

/// Change kinds that only move a claim. Without a fingerprint baseline they count as
/// progress only when the ticket's own record shows recent progress (HS2-MHW3SX).
const CLAIM_KINDS: [&str; 4] = ["claimed", "renewed", "released", "assigned"];

/// How recent a ticket's own progress evidence must be for a first sighting without a
/// baseline to count as progress (HS2-MHW3SX).
const BASELINE_FALLBACK: time::Duration = time::Duration::minutes(2);

/// Change kinds that mean a ticket file was written.
/// `renewed` moves a lease expiry; without it a renewed claim would read as stalled.
const TICKET_KINDS: [&str; 9] = [
    "created", "updated", "changed", "closed", "assigned", "claimed", "renewed", "released",
    "moved",
];

/// Change kinds after which a terminal prompt may have opened or closed (HS2-EGKKA0): a
/// question asked or answered, a permission asked or resolved, or a session connecting or
/// ending (which also ends its prompts).
const PROMPT_KINDS: [&str; 4] = [
    "terminal_question",
    "permission_asked",
    "permission_resolved",
    "terminal_ai_connection",
];

#[derive(Default)]
struct Snapshots {
    seeded: HashSet<String>,
    tickets: HashMap<(String, String), TicketFlags>,
}

/// Router state shared by every clone of [`AppState`].
#[derive(Clone, Default)]
pub(crate) struct NotificationDelivery {
    /// Test override for the built-in notifiers; `None` uses the live ones.
    builtins: Option<Arc<Vec<Arc<dyn Notifier>>>>,
    cooldowns: Cooldowns,
    snapshots: Arc<Mutex<Snapshots>>,
    /// Claim-derived project activity for `project.stopped` (HS2-2MM07G).
    activity: Arc<Mutex<ProjectActivity>>,
    activity_seeded: Arc<Mutex<HashSet<String>>>,
    /// The earliest pending activity check per store, so each store has one timer.
    activity_timers: Arc<Mutex<HashMap<String, OffsetDateTime>>>,
    /// Test override of the release grace; configuration applies otherwise.
    grace_override: Option<time::Duration>,
    /// Last progress fingerprint per `(store, ticket)`, so a claim renewal is not progress,
    /// with when it was seen (Unix ms). Persisted in the live-state record (HS2-MHW3SX).
    fingerprints: Arc<Mutex<HashMap<(String, String), FingerprintRecord>>>,
    /// Last seen Job statuses for `job.finished` and `job.failed` (HS2-FCBYC8).
    pub(crate) jobs: Arc<Mutex<crate::job_notifications::JobSnapshots>>,
}

impl AppState {
    /// Replace the built-in notifiers (tests inject fake transports). External plugins
    /// still load from the machine home.
    pub fn with_notifiers(mut self, notifiers: Vec<Arc<dyn Notifier>>) -> Self {
        self.notification_delivery.builtins = Some(Arc::new(notifiers));
        self
    }

    /// Shorten the idle grace before a project counts as stopped (tests).
    pub fn with_project_idle_grace(mut self, grace: std::time::Duration) -> Self {
        let grace = time::Duration::try_from(grace).unwrap_or(crate::project_activity::IDLE_GRACE);
        self.notification_delivery.grace_override = Some(grace);
        self.notification_delivery.activity =
            Arc::new(Mutex::new(ProjectActivity::with_grace(grace)));
        self
    }

    pub(crate) fn notifier_registry(&self) -> Registry {
        match &self.notification_delivery.builtins {
            Some(builtins) => Registry::with_builtins(
                builtins.as_ref().clone(),
                Some(&Registry::plugins_dir(self.machine_home())),
                Arc::new(hotsheet_notify::notifier::LiveRunner),
            ),
            // HS2-4JVJEV: the built-ins deliver through the lifetime supervisor's approved
            // `notifiers` package, else in process. HS2-V9TA0W: approved third-party
            // notifier packages run on the same lifetime supervisor.
            None => Registry::live_installed(
                self.machine_home(),
                self.notifier_route().as_ref(),
                &hotsheet_notify::notifier_plugin::InstalledNotifiers::shared(
                    Arc::clone(self.code_plugins.host()),
                    self.machine_home(),
                ),
            ),
        }
    }

    pub(crate) fn notification_dispatcher(&self) -> Dispatcher {
        Dispatcher::new(
            Arc::new(self.notifier_registry()),
            Arc::new(self.key_registry()),
            Some(self.machine_home()),
        )
        .with_cooldowns(self.notification_delivery.cooldowns.clone())
    }
}

/// Start the router: seed ticket snapshots off the runtime (subscribed first, so no
/// change is lost meanwhile), then drain the bus without waiting for a slow channel
/// and route events in order on one blocking worker. A halt must not overtake the claim
/// it reports (HS2-QXG1JQ). Returns once seeding finished.
pub async fn spawn_notification_router(state: AppState) -> tokio::task::JoinHandle<()> {
    let mut events = state.events.subscribe();
    let seeding = state.clone();
    let seed = move || {
        // Without a ticket rule there is nothing to compare; a store is seeded on its
        // first change once such a rule exists.
        let config = NotificationConfig::load(seeding.machine_home()).unwrap_or_default();
        if wants(&config, is_ticket_event) {
            seed_all(&seeding);
        }
        if wants(&config, is_job_event) {
            crate::job_notifications::seed_all(&seeding);
        }
        // The live state needs the tracker whether or not a rule names project.stopped.
        apply_windows(&seeding, &config);
        for (store, _) in seeding.host.locations() {
            seed_activity(&seeding, &store);
        }
    };
    if let Err(error) = tokio::task::spawn_blocking(seed).await {
        tracing::warn!(%error, "notification snapshot seeding failed");
    }
    // HS2-CFMSP2: a quiet window or hourly limit can end with no new event to flush it.
    enum Work {
        Change(Box<ChangeEvent>),
        FlushHeld,
    }
    let (queued, mut pending) = tokio::sync::mpsc::unbounded_channel::<Work>();
    // HS2-SDDD2A: the bus task ends when the server stops; the worker then drains what was
    // already queued and ends with it.
    let router = state.clone();
    tokio::task::spawn_blocking(move || {
        while let Some(work) = pending.blocking_recv() {
            match work {
                Work::Change(event) => {
                    route_change_event(&state, &event);
                    // HS2-MZM988: mirror a pushed live state for the macOS screen saver.
                    if event.kind == crate::live_state::LIVE_STATE_KIND {
                        crate::standby_saver::write(&state);
                    }
                }
                Work::FlushHeld => {
                    flush_held(&state);
                    // HS2-MHW3SX: rebuild every hosted store's live state once a minute, so
                    // a quiet project's rates decay; only a changed snapshot is pushed.
                    crate::live_state::refresh_all(&state);
                    // HS2-MZM988: the minute tick also keeps the screen saver's snapshot vouched for.
                    crate::standby_saver::write(&state);
                    // HS2-0JTWR2: the same local tick sends any project digest that is due.
                    crate::digest_delivery::send_due(&state, time::OffsetDateTime::now_utc());
                }
            }
        }
    });
    tokio::spawn(async move {
        // The timer belongs to this router task so aborting the returned handle
        // also stops scheduled deliveries and releases the application state.
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let event = tokio::select! {
                event = events.recv() => event,
                _ = tick.tick() => {
                    if queued.send(Work::FlushHeld).is_err() {
                        break;
                    }
                    continue;
                }
                () = router.stopping() => break,
            };
            match event {
                Ok(event) => {
                    if queued.send(Work::Change(Box::new(event))).is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "notification router fell behind the change bus");
                }
                Err(RecvError::Closed) => break,
            }
        }
    })
}

/// Send each channel whose quiet hours or hourly limit has ended a summary of what it held
/// (HS2-CFMSP2). The router's timer calls this every minute; dispatches also flush first.
pub fn flush_held(state: &AppState) -> Vec<DeliveryRecord> {
    match NotificationConfig::load(state.machine_home()) {
        Ok(config) if !config.channels.is_empty() => {
            state.notification_dispatcher().flush_held(&config)
        }
        _ => Vec::new(),
    }
}

fn wants(config: &NotificationConfig, kind: impl Fn(&EventKind) -> bool) -> bool {
    config
        .rules
        .iter()
        .any(|r| r.enabled && r.events.iter().any(&kind))
}

fn is_job_event(kind: &EventKind) -> bool {
    matches!(kind, EventKind::JobFinished | EventKind::JobFailed)
}

fn is_ticket_event(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::TicketStatusChanged | EventKind::TicketFeedbackNeeded | EventKind::TicketBlocked
    )
}

/// Seed snapshots for every hosted store from its index.
pub fn seed_all(state: &AppState) {
    for (store, _) in state.host.locations() {
        seed_store(state, &store);
    }
}

fn seed_store(state: &AppState, store: &str) {
    let Some(entry) = state.host.get(store) else {
        return;
    };
    let rows = entry
        .index
        .with_lock(|index| index.query(&TicketQuery::default()));
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(store, %error, "could not seed notification snapshots");
            return;
        }
    };
    let mut snapshots = state.notification_delivery.snapshots.lock_or_recover();
    for row in rows {
        snapshots.tickets.insert(
            (store.to_string(), row.id.clone()),
            TicketFlags {
                status: row.status.unwrap_or_default(),
                feedback_needed: row.feedback_needed,
                blocked: row.blocked_reason.is_some_and(|r| !r.trim().is_empty())
                    || !row.blocked_by.is_empty(),
            },
        );
    }
    snapshots.seeded.insert(store.to_string());
}

/// Route one bus event to the configured channels. Returns the delivery records (empty
/// when nothing matched). Public so tests drive the router without a runtime.
pub fn route_change_event(state: &AppState, event: &ChangeEvent) -> Vec<DeliveryRecord> {
    if event.kind == crate::live_state::LIVE_STATE_KIND {
        // The router's own output; nothing feeds back.
        return Vec::new();
    }
    let home = state.machine_home();
    let loaded = NotificationConfig::load(home);
    // HS2-JTTQMY: the claim tracker runs for live state even without a rule.
    let stop_messages = track_activity(state, loaded.as_ref().ok(), event);
    let config = match loaded {
        Ok(config) => config,
        Err(error) => {
            tracing::warn!(%error, "notification config is unreadable; nothing was routed");
            return Vec::new();
        }
    };
    if config.rules.iter().all(|rule| !rule.enabled) {
        return Vec::new();
    }
    let wants = |kinds: &[EventKind]| {
        config
            .rules
            .iter()
            .any(|r| r.enabled && r.events.iter().any(|e| kinds.contains(e)))
    };
    let mut messages = if wants(&[EventKind::ProjectStopped]) {
        stop_messages
    } else {
        Vec::new()
    };
    match event.kind.as_str() {
        "permission_asked" if wants(&[EventKind::PermissionRequested]) => {
            messages.push(permission_message(state, event));
        }
        "notification" if wants(&[EventKind::Notification]) => {
            messages.extend(hub_message(state, event));
        }
        // HS2-FCBYC8: the Job watcher names only the checkout that changed.
        crate::job_watch::CHANGE_KIND if wants(&[EventKind::JobFinished, EventKind::JobFailed]) => {
            messages.extend(crate::job_notifications::messages(state, &event.store));
        }
        kind if TICKET_KINDS.contains(&kind)
            && wants(&[
                EventKind::TicketStatusChanged,
                EventKind::TicketFeedbackNeeded,
                EventKind::TicketBlocked,
            ]) =>
        {
            messages.extend(ticket_messages(state, &config, event));
        }
        _ => {}
    }
    deliver(state, &config, messages)
}

/// Feed one bus event to the claim tracker and refresh the live state of every store it
/// changed. Returns the `project.stopped` messages it produced; the caller sends them only
/// when a rule asks for them.
fn track_activity(
    state: &AppState,
    config: Option<&NotificationConfig>,
    event: &ChangeEvent,
) -> Vec<Message> {
    let kind = event.kind.as_str();
    if PROMPT_KINDS.contains(&kind) {
        // These carry no store of their own: the prompt's worker decides which stores change.
        sync_prompts(state);
        return Vec::new();
    }
    let tracked = matches!(kind, "activity" | "turn_event" | "terminal_halted")
        || TICKET_KINDS.contains(&kind);
    if !tracked {
        return Vec::new();
    }
    match config {
        Some(config) => apply_windows(state, config),
        None => apply_windows(state, &NotificationConfig::default()),
    }
    let messages = match kind {
        "activity" | "turn_event" => {
            let next = state
                .notification_delivery
                .activity
                .lock_or_recover()
                .progress(&event.store, now());
            if let Some(at) = next {
                schedule_activity_check(state, &event.store, at);
            }
            Vec::new()
        }
        "terminal_halted" => halt_messages(state, event),
        _ => observe_activity(state, event),
    };
    crate::live_state::touch(state, &event.store);
    messages
}

/// A model response was recorded for `store` (HS2-PPZQX9): a terminal session's own
/// message, one of its background subagents' messages, or a driven turn's usage. It counts
/// as progress, so a session that mostly waits on background agents keeps last progress
/// current and the live word agrees with it. The caller rebuilds the live state next.
pub(crate) fn note_usage_progress(state: &AppState, store: &str) {
    let next = state
        .notification_delivery
        .activity
        .lock_or_recover()
        .progress(store, now());
    if let Some(at) = next {
        schedule_activity_check(state, store, at);
    }
}

/// The tracker's live read of `store`, seeding it from the index first (HS2-JTTQMY).
pub(crate) fn live_activity(state: &AppState, store: &str, at: OffsetDateTime) -> LiveActivity {
    let seeded = state
        .notification_delivery
        .activity_seeded
        .lock_or_recover()
        .contains(store);
    if !seeded {
        seed_activity(state, store);
    }
    state
        .notification_delivery
        .activity
        .lock_or_recover()
        .live(store, at)
}

pub(crate) fn deliver(
    state: &AppState,
    config: &NotificationConfig,
    messages: Vec<Message>,
) -> Vec<DeliveryRecord> {
    if messages.is_empty() {
        return Vec::new();
    }
    let dispatcher = state.notification_dispatcher();
    let base = hotsheet_notify::links::link_base(state.machine_home(), config);
    let mut records = Vec::new();
    for mut message in messages {
        link(&mut message, base.as_deref(), &|store| {
            state
                .host
                .get(store)
                .map(|entry| entry.store.root().display().to_string())
        });
        for record in dispatcher.dispatch(config, &message) {
            if record.outcome == Outcome::Failed {
                tracing::warn!(
                    channel = record.channel,
                    event = record.event.as_str(),
                    error = record.error.as_deref().unwrap_or_default(),
                    "notification delivery failed"
                );
            }
            records.push(record);
        }
    }
    records
}

/// Point the message at its project and ticket in the client (HS2-04J8WS). The client
/// resolves a checkout id or a project or store path, so a store-scoped event without a
/// linked checkout links by its store root (`store_root`). Without a client origin, no link.
fn link(message: &mut Message, base: Option<&str>, store_root: &dyn Fn(&str) -> Option<String>) {
    let Some(base) = base.filter(|_| message.url.is_none()) else {
        return;
    };
    let project = message
        .checkouts
        .first()
        .cloned()
        .or_else(|| message.store.as_deref().and_then(store_root))
        .or_else(|| message.project.clone());
    if let Some(project) = project {
        let ticket = message.ticket.as_ref().map(|t| t.slug.as_str());
        message.url = Some(hotsheet_notify::links::deep_link(base, &project, ticket));
    }
}

fn project_name(project: &str) -> String {
    std::path::Path::new(project)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.trim_end_matches(".hs2").to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| project.to_string())
}

/// The checkouts that link `root` (a store or project path).
pub(crate) fn linked(state: &AppState, root: &std::path::Path) -> Vec<Checkout> {
    state
        .checkout_registry
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter(|c| {
            crate::watcher::same_path(std::path::Path::new(&c.root), root)
                || c.stores
                    .iter()
                    .any(|s| crate::watcher::same_path(std::path::Path::new(s), root))
        })
        .collect()
}

/// The checkouts that link `root`: their ids, for rule `projects` filters, and the first
/// alias, as the project's display name (HS2-4JG95G).
fn linked_checkouts(state: &AppState, root: &std::path::Path) -> (Vec<String>, Option<String>) {
    let linked = linked(state, root);
    let alias = linked
        .iter()
        .map(|c| c.alias.trim())
        .find(|a| !a.is_empty())
        .map(str::to_owned);
    (linked.into_iter().map(|c| c.id).collect(), alias)
}

/// Checkout ids and display name for a hosted store.
pub(crate) fn store_identity(state: &AppState, store: &str) -> (Vec<String>, String) {
    match state.host.get(store) {
        Some(entry) => {
            let root = entry.store.root().to_path_buf();
            let (checkouts, alias) = linked_checkouts(state, &root);
            let name = alias.unwrap_or_else(|| project_name(&root.display().to_string()));
            (checkouts, name)
        }
        None => (Vec::new(), project_name(store)),
    }
}

fn permission_message(state: &AppState, event: &ChangeEvent) -> Message {
    let (checkouts, alias) = linked_checkouts(state, std::path::Path::new(&event.store));
    let name = alias.unwrap_or_else(|| project_name(&event.store));
    let tool = if event.slug.is_empty() {
        "An AI tool"
    } else {
        &event.slug
    };
    let mut message = Message::new(
        EventKind::PermissionRequested,
        format!("{tool} needs permission in {name}"),
    );
    message.body =
        format!("**{tool}** is waiting for a permission decision in Hot Sheet project **{name}**.");
    message.severity = Severity::Warning;
    message.project = Some(event.store.clone());
    message.project_name = Some(name);
    message.checkouts = checkouts;
    message.dedupe_key = Some(format!("permission:{}", event.id));
    message
}

fn hub_message(state: &AppState, event: &ChangeEvent) -> Option<Message> {
    let published = state
        .notifications
        .list(None, None, None, None)
        .into_iter()
        .find(|n| n.id == event.id)?;
    let mut lines = published.message.lines();
    let title = lines.next().unwrap_or_default().trim().to_string();
    let mut message = Message::new(EventKind::Notification, title);
    message.body = lines.collect::<Vec<_>>().join("\n").trim().to_string();
    message.severity = Severity::parse_lenient(&published.severity);
    message.project = published.checkout.clone();
    message.project_name = published.checkout.as_deref().map(project_name);
    message.store = published.store.clone();
    message.ticket = published.ticket.map(|slug| TicketFacts {
        slug,
        ..TicketFacts::default()
    });
    message.dedupe_key = published.dedupe_key;
    Some(message)
}

fn wire(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn flags_of(ticket: &Ticket) -> TicketFlags {
    TicketFlags {
        status: wire(ticket.status),
        feedback_needed: ticket.feedback_needed(),
        blocked: ticket
            .blocked_reason
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty())
            || !ticket.blocked_by.is_empty(),
    }
}

/// A ticket as the shared transition logic reads it (HS2-8VAXXA).
pub fn ticket_state(ticket: &Ticket) -> TicketState {
    TicketState {
        id: ticket.id.to_string(),
        slug: ticket.slug.clone(),
        title: ticket.title.clone(),
        category: ticket.category.clone(),
        priority: wire(ticket.priority),
        tags: ticket.tags.clone(),
        blocked_reason: ticket.blocked_reason.clone(),
        flags: flags_of(ticket),
        views: Vec::new(),
    }
}

fn ticket_messages(
    state: &AppState,
    config: &NotificationConfig,
    event: &ChangeEvent,
) -> Vec<Message> {
    let Ok(id) = Ulid::from_string(&event.id) else {
        return Vec::new();
    };
    let Some(entry) = state.host.get(&event.store) else {
        return Vec::new();
    };
    let Ok(ticket) = entry.store.read_ticket(&id) else {
        return Vec::new();
    };
    let mut current = ticket_state(&ticket);
    // HS2-G8NXNC: which saved views a rule names that this ticket is in.
    let checkouts = linked(state, entry.store.root());
    let at = now();
    current.views = hotsheet_notify::views::memberships(config, &checkouts, |checkout, q| {
        // HS2-VPG8XA: `has:commit` scans this checkout's repository, only when evaluated.
        let has_commit = || {
            crate::code_review::slugs_with_commits(
                std::path::Path::new(&checkout.root),
                std::slice::from_ref(&ticket.slug),
            )
            .is_ok_and(|found| !found.is_empty())
        };
        q.matches_with_commits(&ticket, at, &has_commit)
    });
    let previous = {
        let mut snapshots = state.notification_delivery.snapshots.lock_or_recover();
        if !snapshots.seeded.contains(&event.store) {
            // A store hosted after startup: its first change only records the baseline.
            drop(snapshots);
            seed_store(state, &event.store);
            snapshots = state.notification_delivery.snapshots.lock_or_recover();
        }
        snapshots.tickets.insert(
            (event.store.clone(), event.id.clone()),
            current.flags.clone(),
        )
    };
    let (checkouts, project_name) = store_identity(state, &event.store);
    let origin = Origin {
        store: event.store.clone(),
        checkouts,
        project_name,
    };
    transition_messages(
        previous.as_ref(),
        &current,
        event.kind == "created",
        &origin,
    )
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

/// Seed a store's activity tracker (HS2-2MM07G): restore the persisted live-state record
/// (HS2-MHW3SX), recover progress times from the tickets themselves, and reconcile claims
/// with the index, which wins.
fn seed_activity(state: &AppState, store: &str) {
    seed_activity_at(state, store, now());
}

/// [`seed_activity`] at a given clock. Public so tests can simulate a restart.
pub fn seed_activity_at(state: &AppState, store: &str, now: OffsetDateTime) {
    let Some(entry) = state.host.get(store) else {
        return;
    };
    let rows = match entry
        .index
        .with_lock(|index| index.query(&TicketQuery::default()))
    {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(store, %error, "could not seed project activity");
            return;
        }
    };
    let record = LiveRecord::load(&entry.store);
    if let Some(record) = &record {
        let mut fingerprints = state.notification_delivery.fingerprints.lock_or_recover();
        for (ticket, fingerprint) in &record.fingerprints {
            fingerprints
                .entry((store.to_string(), ticket.clone()))
                .or_insert(*fingerprint);
        }
    }
    let evidence = recent_progress(&entry.store, &rows, now);
    let claims: Vec<SeedClaim> = rows
        .into_iter()
        .filter_map(|row| {
            let expires = row
                .claim_lease_expires_at
                .as_deref()
                .and_then(|at| hotsheet_model::Timestamp::new(at).instant())?;
            Some(SeedClaim {
                ticket: row.id,
                slug: row.slug,
                worker: row.claimed_by?,
                expires,
            })
        })
        .collect();
    let next = {
        let mut activity = state.notification_delivery.activity.lock_or_recover();
        if let Some(persisted) = record.as_ref().and_then(|r| r.activity.clone()) {
            activity.restore(store, persisted);
        }
        activity.recover_updated(store, evidence, now);
        activity.seed_claims(store, claims, now)
    };
    crate::live_state::restore(state, store, record.as_ref());
    state
        .notification_delivery
        .activity_seeded
        .lock_or_recover()
        .insert(store.to_string());
    if let Some(at) = next {
        schedule_activity_check(state, store, at);
    }
}

/// Progress times the tickets record themselves (HS2-MHW3SX), for tickets the index shows
/// written inside the updated window: each ticket's latest note, completion, verification,
/// close, or creation time. Title edits leave no trace, so this is a best-effort floor.
fn recent_progress(
    store: &hotsheet_ticketing::FsStore,
    rows: &[hotsheet_ticketing::wire::TicketRow],
    now: OffsetDateTime,
) -> Vec<(String, OffsetDateTime)> {
    rows.iter()
        .filter(|row| {
            row.updated_at
                .as_deref()
                .and_then(|at| hotsheet_model::Timestamp::new(at).instant())
                .is_some_and(|at| at + UPDATED_WINDOW > now)
        })
        .filter_map(|row| {
            let id = Ulid::from_string(&row.id).ok()?;
            let ticket = store.read_ticket(&id).ok()?;
            progress_evidence(&ticket).map(|at| (row.id.clone(), at))
        })
        .collect()
}

/// The latest progress a ticket records itself: a note added, a status reached, or its
/// creation. Claims, renewals, and note edits leave none (HS2-MHW3SX).
pub fn progress_evidence(ticket: &Ticket) -> Option<OffsetDateTime> {
    ticket
        .notes
        .iter()
        .map(|note| &note.created_at)
        .chain(ticket.completed_at.iter())
        .chain(ticket.verified_at.iter())
        .chain(ticket.closed_at.iter())
        .chain(std::iter::once(&ticket.created_at))
        .filter_map(hotsheet_model::Timestamp::instant)
        .max()
}

/// Whether a write with no fingerprint baseline is progress (HS2-MHW3SX): a new ticket is;
/// a content write is; a claim-only or watcher-observed write is when the ticket's own
/// record shows progress within [`BASELINE_FALLBACK`].
fn progressed_without_baseline(kind: &str, ticket: &Ticket, now: OffsetDateTime) -> bool {
    if kind == "created" {
        return true;
    }
    if kind != "changed" && !CLAIM_KINDS.contains(&kind) {
        return true;
    }
    progress_evidence(ticket).is_some_and(|at| at <= now && at + BASELINE_FALLBACK > now)
}

/// The store's tracker state and fingerprints for its live-state record (HS2-MHW3SX).
pub(crate) fn persisted_inputs(
    state: &AppState,
    store: &str,
    now: OffsetDateTime,
) -> (
    Option<ActivityRecord>,
    std::collections::BTreeMap<String, FingerprintRecord>,
) {
    let activity = state
        .notification_delivery
        .activity
        .lock_or_recover()
        .export(store, now);
    let fingerprints = state
        .notification_delivery
        .fingerprints
        .lock_or_recover()
        .iter()
        .filter(|((owner, _), _)| owner == store)
        .map(|((_, ticket), fingerprint)| (ticket.clone(), *fingerprint))
        .collect();
    (activity, fingerprints)
}

/// Feed one changed ticket's claim to the activity tracker. A period whose grace already
/// ended is reported first, so a late claim never swallows a stop.
fn observe_activity(state: &AppState, event: &ChangeEvent) -> Vec<Message> {
    let Ok(id) = Ulid::from_string(&event.id) else {
        return Vec::new();
    };
    let Some(entry) = state.host.get(&event.store) else {
        return Vec::new();
    };
    let Ok(ticket) = entry.store.read_ticket(&id) else {
        return Vec::new();
    };
    let seeded = state
        .notification_delivery
        .activity_seeded
        .lock_or_recover()
        .contains(&event.store);
    if !seeded {
        // The index already holds this change, so the seed is the baseline.
        seed_activity(state, &event.store);
    }
    observe_ticket(state, event, &ticket, now())
}

/// [`observe_activity`] for a ticket already read, at a given clock (tests drive restarts).
pub fn observe_ticket(
    state: &AppState,
    event: &ChangeEvent,
    ticket: &Ticket,
    now: OffsetDateTime,
) -> Vec<Message> {
    let claim = ticket.claimed_by.clone().zip(
        ticket
            .claim_lease_expires_at
            .as_ref()
            .and_then(hotsheet_model::Timestamp::instant),
    );
    // HS2-04NWYT: the router reads the ticket when it routes the event, not when the event
    // was written. A claim whose work and release all landed before its `claimed` event was
    // routed is read already released, so the claim is taken from the ticket's own claim
    // history; it still opened (and ends) an active period.
    let missed_claim = (event.kind == "claimed" && claim.is_none())
        .then(|| {
            ticket
                .claim_history
                .iter()
                .rev()
                .find(|entry| entry.kind == hotsheet_model::ClaimEventKind::Claim)
        })
        .flatten()
        .and_then(|entry| {
            let expires = entry
                .lease_expires_at
                .as_ref()
                .and_then(hotsheet_model::Timestamp::instant)?;
            Some((entry.worker.clone(), expires))
        });
    let fingerprint = progress_fingerprint(ticket);
    let previous = state
        .notification_delivery
        .fingerprints
        .lock_or_recover()
        .insert(
            (event.store.clone(), event.id.clone()),
            FingerprintRecord {
                hash: fingerprint,
                seen_ms: (now.unix_timestamp_nanos() / 1_000_000) as i64,
            },
        )
        .map(|previous| previous.hash);
    let observation = ClaimObservation {
        ticket: event.id.clone(),
        slug: ticket.slug.clone(),
        claim,
        // HS2-4ZDTFB: when it was completed, not only that it is, so a write to a ticket
        // finished before the active period does not list it as completed in that period.
        completed_at: matches!(
            ticket.status,
            hotsheet_model::Status::Completed | hotsheet_model::Status::Verified
        )
        .then(|| ticket.completed_at.as_ref().or(ticket.verified_at.as_ref()))
        .flatten()
        .and_then(hotsheet_model::Timestamp::instant),
        // A write that changes the fingerprint is progress, a claim renewal alone is not.
        // Without a baseline (a ticket the persisted record never saw), the change kind
        // and the ticket's own record decide (HS2-MHW3SX).
        progressed: previous.map_or_else(
            || progressed_without_baseline(&event.kind, ticket, now),
            |p| p != fingerprint,
        ),
    };
    let (report, next) = {
        let mut activity = state.notification_delivery.activity.lock_or_recover();
        let (report, _) = activity.check(&event.store, now);
        if let Some(missed) = missed_claim
            && !activity.holds_claim(&event.store, &event.id)
        {
            activity.observe(
                &event.store,
                ClaimObservation {
                    ticket: event.id.clone(),
                    slug: ticket.slug.clone(),
                    claim: Some(missed),
                    completed_at: None,
                    progressed: false,
                },
                now,
            );
        }
        let next = activity.observe(&event.store, observation, now);
        (report, next)
    };
    if let Some(at) = next {
        schedule_activity_check(state, &event.store, at);
    }
    report
        .map(|report| stop_message(state, &event.store, &report))
        .into_iter()
        .collect()
}

/// Arm one event-driven timer per store for its earliest pending deadline. No timer is
/// armed outside a Tokio runtime (synchronous tests call [`check_project_activity`]).
fn schedule_activity_check(state: &AppState, store: &str, at: OffsetDateTime) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    {
        let mut timers = state
            .notification_delivery
            .activity_timers
            .lock_or_recover();
        if timers.get(store).is_some_and(|pending| *pending <= at) {
            return;
        }
        timers.insert(store.to_string(), at);
    }
    let delay = std::time::Duration::try_from(at - now()).unwrap_or_default();
    let state = state.clone();
    let store = store.to_string();
    runtime.spawn(async move {
        tokio::time::sleep(delay).await;
        let fired = {
            let mut timers = state
                .notification_delivery
                .activity_timers
                .lock_or_recover();
            // A later observation may have armed an earlier timer; only the owner fires.
            if timers.get(&store) == Some(&at) {
                timers.remove(&store);
                true
            } else {
                false
            }
        };
        if fired {
            let _ =
                tokio::task::spawn_blocking(move || check_project_activity(&state, &store, now()))
                    .await;
        }
    });
}

/// Run a store's activity check at `now`, deliver a stop report, and arm the next
/// deadline. Public so tests drive the clock directly.
pub fn check_project_activity(
    state: &AppState,
    store: &str,
    now: OffsetDateTime,
) -> Vec<DeliveryRecord> {
    if let Ok(config) = NotificationConfig::load(state.machine_home()) {
        apply_windows(state, &config);
    }
    let (report, next) = state
        .notification_delivery
        .activity
        .lock_or_recover()
        .check(store, now);
    if let Some(at) = next {
        schedule_activity_check(state, store, at);
    }
    // A deadline (lease, grace, idle window) moves the live word even without a report.
    crate::live_state::touch(state, store);
    let Some(report) = report else {
        return Vec::new();
    };
    let config = match NotificationConfig::load(state.machine_home()) {
        Ok(config) => config,
        Err(error) => {
            tracing::warn!(%error, "notification config is unreadable; project stop not routed");
            return Vec::new();
        }
    };
    let message = stop_message(state, store, &report);
    deliver(state, &config, vec![message])
}

fn stop_message(state: &AppState, store: &str, report: &StopReport) -> Message {
    let (checkouts, name) = store_identity(state, store);
    let (title, severity) = match report.reason {
        StopReason::Finished => (
            format!("Hot Sheet project {name} has stopped working on tickets"),
            Severity::Warning,
        ),
        StopReason::Stalled => (
            format!("Hot Sheet project {name} has stalled"),
            Severity::Error,
        ),
        StopReason::Idle => (
            format!("Hot Sheet project {name} may be stuck"),
            Severity::Warning,
        ),
        StopReason::Halted => (
            format!("Hot Sheet project {name}: an AI session halted"),
            Severity::Error,
        ),
    };
    let held = report
        .held
        .iter()
        .map(|(slug, worker)| format!("**{}** (worker {})", escape(slug), escape(worker)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut body = match report.reason {
        StopReason::Finished => "No AI session holds a ticket claim any more.".to_string(),
        StopReason::Stalled => {
            let claims: Vec<String> = report
                .stalled
                .iter()
                .map(|(slug, worker)| format!("**{}** (worker {})", escape(slug), escape(worker)))
                .collect();
            format!(
                "The claim on {} expired without renewal, so its session may be stuck or gone.",
                claims.join(", ")
            )
        }
        StopReason::Idle => {
            let minutes = report
                .last_progress
                .map(|at| (OffsetDateTime::now_utc() - at).whole_minutes().max(1))
                .unwrap_or(0);
            format!("No AI progress for about {minutes} minutes while {held} is claimed.")
        }
        StopReason::Halted => format!(
            "The session working {held} halted: {}",
            escape(report.detail.as_deref().unwrap_or("no reason given"))
        ),
    };
    if matches!(report.reason, StopReason::Idle | StopReason::Halted) {
        // The session is still running; a completion summary would be premature.
    } else if report.completed.is_empty() {
        body.push_str("\n\nNo tickets were completed in this session.");
    } else {
        let slugs: Vec<String> = report.completed.iter().map(|s| escape(s)).collect();
        body.push_str(&format!("\n\nCompleted: {}.", slugs.join(", ")));
    }
    let mut message = Message::new(EventKind::ProjectStopped, title);
    message.body = body;
    message.severity = severity;
    message.project = Some(store.to_string());
    message.project_name = Some(name);
    message.checkouts = checkouts;
    message.store = Some(store.to_string());
    message.dedupe_key = Some(match report.reason {
        StopReason::Idle => format!(
            "project-idle:{store}:{}",
            report
                .last_progress
                .unwrap_or(report.active_since)
                .unix_timestamp()
        ),
        _ => format!(
            "project-stopped:{store}:{}",
            report.active_since.unix_timestamp()
        ),
    });
    message
}

/// Apply the configured `project.stopped` windows, unless a test fixed the grace.
fn apply_windows(state: &AppState, config: &NotificationConfig) {
    let timing = config.project_activity.clone().unwrap_or_default();
    let grace = state
        .notification_delivery
        .grace_override
        .unwrap_or_else(|| {
            timing
                .grace_seconds
                .map_or(crate::project_activity::IDLE_GRACE, |s| {
                    time::Duration::seconds(s as i64)
                })
        });
    let idle = match timing.idle_minutes {
        Some(0) => None,
        Some(minutes) => Some(time::Duration::minutes(minutes as i64)),
        None => Some(crate::project_activity::IDLE_WINDOW),
    };
    state
        .notification_delivery
        .activity
        .lock_or_recover()
        .set_windows(grace, idle);
}

/// What counts as progress on a ticket: notes, status, phase, title, and details. A claim
/// renewal changes none of them. A stable FNV-1a hash, because the live-state record keeps
/// it across restarts and toolchains (HS2-MHW3SX).
pub fn progress_fingerprint(ticket: &Ticket) -> u64 {
    let phase = ticket.started_phase.map(wire).unwrap_or_default();
    // HS2-93AD2X: the notes' and details' content, not their count and length, so an
    // in-place note edit or a same-length details rewrite is progress too.
    let mut fields = vec![
        ticket.notes.len().to_string(),
        wire(ticket.status),
        phase,
        ticket.title.clone(),
        ticket.details.clone(),
    ];
    for note in &ticket.notes {
        fields.push(note.id.to_string());
        fields.push(note.text.clone());
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for field in &fields {
        for byte in field.bytes().chain(std::iter::once(0x1f)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// A halted terminal: remember the halt for the live state and report every store where its
/// worker holds a live claim. A `terminal_halted` without a message is the resume.
fn halt_messages(state: &AppState, event: &ChangeEvent) -> Vec<Message> {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return Vec::new();
    };
    let Some(worker) =
        runtime.block_on(crate::routes::terminals::terminal_worker(state, &event.id))
    else {
        return Vec::new();
    };
    let Some(halt) = event.message.clone() else {
        let resumed = state
            .notification_delivery
            .activity
            .lock_or_recover()
            .resumed(&worker);
        for store in resumed {
            crate::live_state::touch(state, &store);
        }
        return Vec::new();
    };
    let at = now();
    let detail = halt_detail(state, &event.id, &halt, at);
    let (reports, halted) = {
        let mut activity = state.notification_delivery.activity.lock_or_recover();
        let reports = activity.halted(&worker, &halt, at);
        (reports, activity.note_halt_with(&worker, &halt, detail, at))
    };
    for store in halted {
        crate::live_state::touch(state, &store);
    }
    reports
        .into_iter()
        .map(|(store, report)| {
            let mut message = stop_message(state, &store, &report);
            message.dedupe_key = Some(format!("project-halt:{store}:{}:{halt}", event.id));
            message
        })
        .collect()
}

/// The stuck cause behind terminal `id`'s halt (HS2-EGKKA0): whether its tool reported a usage
/// or rate limit and, when the message states one exactly, when it resets. The halt record is
/// read only while it still carries the announced message; otherwise the cause is unknown.
fn halt_detail(
    state: &AppState,
    id: &str,
    message: &str,
    at: OffsetDateTime,
) -> crate::project_activity::HaltDetail {
    let (error_type, reported_at) =
        crate::routes::terminals::terminal_halt_kind(state, id, message).unwrap_or_default();
    let usage_limit = crate::stuck_causes::is_usage_limit(&error_type);
    let halted_at = reported_at.unwrap_or(at);
    crate::project_activity::HaltDetail {
        terminal: Some(id.to_string()),
        usage_limit,
        resets_at: usage_limit
            .then(|| crate::stuck_causes::reported_reset(message, halted_at))
            .flatten(),
    }
}

/// Re-read which terminal prompts each worker's session waits at (HS2-EGKKA0) after a question,
/// permission, or AI-connection change, and refresh the stores whose shown prompts changed.
/// One terminal list per event; nothing polls.
fn sync_prompts(state: &AppState) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let Some(workers) = runtime.block_on(crate::routes::terminals::terminal_workers(state)) else {
        return;
    };
    let current = crate::routes::terminals::awaiting_prompts(state, &workers);
    let changed = state
        .notification_delivery
        .activity
        .lock_or_recover()
        .sync_prompts(current, now());
    for store in changed {
        crate::live_state::touch(state, &store);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_prefer_a_checkout_and_keep_an_existing_url() {
        let mut message = Message::new(EventKind::TicketBlocked, "t");
        message.store = Some("store-1".into());
        message.ticket = Some(TicketFacts {
            slug: "HS2-9".into(),
            ..TicketFacts::default()
        });
        let roots = |store: &str| (store == "store-1").then(|| "/work/demo.hs2".to_string());
        link(&mut message, None, &roots);
        assert_eq!(message.url, None, "no client origin, no link");
        link(&mut message, Some("http://hs.test"), &roots);
        assert_eq!(
            message.url.as_deref(),
            Some("http://hs.test/?project=%2Fwork%2Fdemo.hs2&ticket=HS2-9"),
            "a store links by its root, which the client resolves"
        );
        message.url = None;
        message.store = Some("unhosted".into());
        message.project = Some("/work/project".into());
        link(&mut message, Some("http://hs.test"), &roots);
        assert_eq!(
            message.url.as_deref(),
            Some("http://hs.test/?project=%2Fwork%2Fproject&ticket=HS2-9")
        );
        message.url = None;
        message.checkouts = vec!["rocket-ab12".into()];
        link(&mut message, Some("http://hs.test"), &roots);
        assert_eq!(
            message.url.as_deref(),
            Some("http://hs.test/?project=rocket-ab12&ticket=HS2-9")
        );
        message.url = Some("https://elsewhere.test".into());
        link(&mut message, Some("http://hs.test"), &roots);
        assert_eq!(message.url.as_deref(), Some("https://elsewhere.test"));
    }

    fn ticket(created: &str) -> Ticket {
        Ticket::new(
            Ulid::from_string("01M6N3H10PF7JHA3VHWS72N5Z1").unwrap(),
            "HS2-A",
            "Title",
            "task",
            hotsheet_model::Timestamp::new(created),
            hotsheet_model::Timestamp::new(created),
        )
    }

    fn note(at: &str) -> hotsheet_model::Note {
        hotsheet_model::Note {
            id: Ulid::from_string("01M6N3H10PF7JHA3VHWS72N5Z2").unwrap(),
            kind: hotsheet_model::NoteKind::Regular,
            kind_explicit: false,
            created_at: hotsheet_model::Timestamp::new(at),
            edited_at: hotsheet_model::Timestamp::new(at),
            summary: None,
            confidence: None,
            feedback_for: None,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "n".into(),
        }
    }

    fn instant(at: &str) -> OffsetDateTime {
        hotsheet_model::Timestamp::new(at).instant().unwrap()
    }

    #[test]
    fn hs2_mhw3sx_fingerprint_is_stable_and_ignores_claims() {
        let mut t = ticket("2027-01-15T06:00:00Z");
        // A fixed value: the live-state record keeps it across restarts and toolchains.
        // HS2-93AD2X changed it once by hashing note and details content: the first write
        // after that upgrade reads as progress, as for a ticket the record never saw.
        assert_eq!(progress_fingerprint(&t), 0x02c3_7df8_5545_4aab);
        let base = progress_fingerprint(&t);
        t.claimed_by = Some("w1".into());
        assert_eq!(progress_fingerprint(&t), base, "a claim is not progress");
        t.notes.push(note("2027-01-15T06:10:00Z"));
        assert_ne!(progress_fingerprint(&t), base);
        let mut titled = ticket("2027-01-15T06:00:00Z");
        titled.title = "Other".into();
        assert_ne!(progress_fingerprint(&titled), base);
    }

    /// HS2-93AD2X: content changes that keep the counts and lengths are progress too.
    #[test]
    fn hs2_93ad2x_same_length_note_and_details_edits_are_progress() {
        let mut t = ticket("2027-01-15T06:00:00Z");
        t.details = "Fix teh parser".into();
        t.notes.push(note("2027-01-15T06:10:00Z"));
        t.notes[0].text = "Step one is done".into();
        let base = progress_fingerprint(&t);
        // An in-place edit of an existing note's body, same length.
        t.notes[0].text = "Step two is done".into();
        let edited = progress_fingerprint(&t);
        assert_ne!(edited, base, "an in-place note edit is progress");
        // A details rewrite to new text of the same length.
        t.details = "Fix the parser".into();
        assert_ne!(
            progress_fingerprint(&t),
            edited,
            "a same-length details edit is progress"
        );
        // Unchanged content keeps the same fingerprint.
        assert_eq!(progress_fingerprint(&t), progress_fingerprint(&t.clone()));
    }

    #[test]
    fn hs2_mhw3sx_progress_without_a_baseline_follows_kind_and_recent_evidence() {
        let now = instant("2027-01-15T08:00:00Z");
        let mut t = ticket("2027-01-15T06:00:00Z");
        assert_eq!(progress_evidence(&t), Some(instant("2027-01-15T06:00:00Z")));
        // Creation and content writes are progress; claim-only and watcher writes need
        // recent evidence.
        assert!(progressed_without_baseline("created", &t, now));
        assert!(progressed_without_baseline("updated", &t, now));
        assert!(progressed_without_baseline("closed", &t, now));
        for kind in ["changed", "claimed", "renewed", "released", "assigned"] {
            assert!(!progressed_without_baseline(kind, &t, now), "{kind}");
        }
        t.notes.push(note("2027-01-15T07:59:00Z"));
        assert!(progressed_without_baseline("changed", &t, now));
        assert!(progressed_without_baseline("renewed", &t, now));
        // Evidence just outside the fallback window, or in the future, is not.
        assert!(!progressed_without_baseline(
            "changed",
            &t,
            instant("2027-01-15T08:01:00Z")
        ));
        assert!(!progressed_without_baseline(
            "changed",
            &t,
            instant("2027-01-15T07:58:00Z")
        ));
        t.closed_at = Some(hotsheet_model::Timestamp::new("2027-01-15T07:59:30Z"));
        assert_eq!(progress_evidence(&t), Some(instant("2027-01-15T07:59:30Z")));
    }

    #[test]
    fn labels_and_project_names_read_naturally() {
        assert_eq!(project_name("/work/hotsheet2.hs2"), "hotsheet2");
        assert_eq!(project_name("plain"), "plain");
        assert_eq!(escape("a*b_[c]"), "a\\*b\\_\\[c\\]");
    }
}
