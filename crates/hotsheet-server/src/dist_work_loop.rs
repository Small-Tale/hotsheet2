//! The server-hosted **distributed driving loop** (`docs/13`, HS2-DTPX2V follow-up to
//! HS2-E7RXXR). The distributed self-claim *cycle* is done in the engine
//! ([`hotsheet_ticketing::distwork::work_once`]): self-claim the next ticket over the
//! shared remote, drive it, then keep or drop the lease by outcome. This module is the
//! **server-side orchestration** around it — the background thread that runs a work cycle
//! across every hosted store that opts in and has a remote, on a cadence, with a
//! worker-pool bound and a periodic expired-marker sweep.
//!
//! The **drive** (the actual AI turn) is *injected*: production supplies a
//! `live::run_trigger`-backed closure (spawn codex/claude per claimed ticket), while tests
//! supply a fake. That keeps the whole pass — participation filter, `NoRemote` skip,
//! concurrency bound, sweep, outcome aggregation — unit-testable against real bare-remote
//! clones with no AI tool in the loop. The live drive wiring itself (which spawns real
//! tools and can't be unit-tested) is the remaining live-only piece (HS2-1TY7GC).

use hotsheet_sync::LockExt;
use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use hotsheet_model::Timestamp;
use hotsheet_ticketing::distwork::WorkOutcome;
use hotsheet_ticketing::{DistError, FsStore, distclaim, distwork};

use crate::AppState;

/// The base interval between driving passes.
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(15);

/// Which hosted stores the driving loop participates in.
#[derive(Debug, Clone, Default)]
pub enum Participation {
    /// Every hosted store that has a git remote (local-only stores are skipped). The
    /// default — the loop drives whatever the machine server hosts and can coordinate over.
    #[default]
    AllWithRemote,
    /// Only these store URL ids (still additionally requiring a remote). Opt-in by id.
    Only(HashSet<String>),
}

/// How the server-hosted driving loop behaves. **Off by default** (`enabled: false`) — a
/// server drives AI tools only when explicitly turned on, like the live-tool test tier.
#[derive(Debug, Clone)]
pub struct DistWorkConfig {
    /// Master switch. When false, [`spawn_dist_work_loop`] returns an inert handle.
    pub enabled: bool,
    /// The worker id recorded on claims (a git email identifies the machine/operator).
    pub worker: String,
    /// Lease length for each claim, in minutes.
    pub lease_minutes: i64,
    /// The most tickets this server drives concurrently across all hosted stores in one
    /// pass (a worker-pool bound). One claim is taken per store per pass, so this also caps
    /// how many stores advance per pass.
    pub max_in_flight: usize,
    /// Which stores participate.
    pub participation: Participation,
    /// The plugin id of the AI tool to spawn per claimed ticket (e.g. `"codex"`), used by
    /// [`live_drive`]. Ignored by an injected test drive.
    pub tool: String,
    /// The per-turn prompt handed to the tool (defaults to [`DEFAULT_WORK_PROMPT`]).
    pub prompt: String,
}

/// The default per-turn prompt for the server driving loop — take the one claimed ticket,
/// implement it, mark it completed. Mirrors the CLI `work` loop's prompt.
pub const DEFAULT_WORK_PROMPT: &str = "You have claimed one Hot Sheet ticket. Read it (the \
     hotsheet tools or `hotsheet-cli show <slug>`), set it started, implement it, and mark it \
     completed with a note on what you did. Do just that one ticket, then stop.";

impl Default for DistWorkConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            worker: "server".to_string(),
            lease_minutes: 30,
            max_in_flight: 1,
            participation: Participation::AllWithRemote,
            tool: String::new(),
            prompt: DEFAULT_WORK_PROMPT.to_string(),
        }
    }
}

impl DistWorkConfig {
    /// Whether a store (by URL id) is in the participating set (the remote check is
    /// separate — it surfaces as [`StorePass::Skipped`] at claim time via `NoRemote`).
    pub fn participating(&self, store_id: &str) -> bool {
        match &self.participation {
            Participation::AllWithRemote => true,
            Participation::Only(ids) => ids.contains(store_id),
        }
    }
}

/// What one store did in a driving pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorePass {
    /// A ticket was claimed and driven; carries its id (as a string) + the outcome.
    Worked(String, WorkOutcome),
    /// Nothing claimable this pass (queue drained, or every candidate lost the race).
    Idle,
    /// Skipped: not participating, no git remote (local-only), or the in-flight cap was hit.
    Skipped,
    /// A real error opening the store or talking to its remote (not a lost race).
    Errored(String),
}

/// Run **one** driving pass across the hosted stores: sweep expired markers, then for each
/// participating store with a remote drive one self-claimed ticket via `drive`, up to
/// `max_in_flight` driven tickets total. Pure over the injected `drive` and `now`, so the
/// orchestration is fully testable with a fake tool.
pub fn work_pass<D>(
    state: &AppState,
    cfg: &DistWorkConfig,
    now: &Timestamp,
    drive: &D,
) -> Vec<(String, StorePass)>
where
    D: Fn(&FsStore, &hotsheet_model::Ulid) -> WorkOutcome,
{
    let Some(_lifecycle_guard) = state.begin_background_work() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut in_flight = 0usize;
    for (id, root) in state.hosted_store_roots() {
        if !cfg.participating(&id) {
            out.push((id, StorePass::Skipped));
            continue;
        }
        let store = match FsStore::open(Path::new(&root)) {
            Ok(s) => s,
            Err(e) => {
                out.push((id, StorePass::Errored(e.to_string())));
                continue;
            }
        };
        // Reap any markers whose lease lapsed (best-effort — a NoRemote store just yields 0).
        let _ = distclaim::sweep_expired(store.root(), now);

        if in_flight >= cfg.max_in_flight {
            // At the worker-pool bound — don't claim more this pass.
            out.push((id, StorePass::Skipped));
            continue;
        }
        match distwork::work_once(&store, &cfg.worker, cfg.lease_minutes, now, |wid| {
            drive(&store, wid)
        }) {
            Ok(Some((wid, outcome))) => {
                in_flight += 1;
                out.push((id, StorePass::Worked(wid.to_string(), outcome)));
            }
            Ok(None) => out.push((id, StorePass::Idle)),
            // A store with no remote is a local-only project — harmless, just skipped.
            Err(DistError::NoRemote) => out.push((id, StorePass::Skipped)),
            Err(e) => out.push((id, StorePass::Errored(e.to_string()))),
        }
    }
    out
}

// ---- the production (live) drive (HS2-1TY7GC) ------------------------------------

/// Map one driven turn to a [`WorkOutcome`] (pure, testable in isolation): a failed or
/// interrupted turn releases the claim for another worker to retry; a completed turn that
/// took the ticket **out of the open/claimable set** is done; one that left it open but
/// changed it keeps the lease for another turn; a completed turn with **no progress**
/// releases (the stall guard, mirroring the CLI `work` loop's thrash guard).
pub fn outcome_from_turn(
    done: hotsheet_aitools::DoneReason,
    after_open: bool,
    progressed: bool,
) -> WorkOutcome {
    use hotsheet_aitools::DoneReason;
    match done {
        DoneReason::Failed { .. } | DoneReason::Interrupted => WorkOutcome::Failed,
        DoneReason::Completed => {
            if !after_open {
                WorkOutcome::Completed
            } else if progressed {
                WorkOutcome::Continued
            } else {
                WorkOutcome::Failed
            }
        }
    }
}

/// The **production** drive: spawn `tool` on each claimed ticket via a launch-safe
/// [`SafeTrigger`](hotsheet_aitools::SafeTrigger) and map the turn to a [`WorkOutcome`].
/// Live-only (spawns a real AI tool), so it isn't unit-tested; the pure mapping
/// ([`outcome_from_turn`]) and the loop orchestration ([`work_pass`]) are. Any error
/// (tool not set up, launch failure, …) becomes `Failed` so the claim releases for retry.
/// The server handles the live drive threads through to each driven turn: the permission
/// bridge (codex approvals block on it), the shared connection registry (GET /connections),
/// and the server's own URL+secret to inject so a driven tool's permission hook can reach
/// the route-back (HS2-XCTAHM). All optional — a bare loop drives with none.
#[derive(Clone, Default)]
pub struct LiveDriveCtx {
    pub journal_home: Option<std::path::PathBuf>,
    pub permission_bridge: Option<std::sync::Arc<hotsheet_aitools::SharedPermissionBridge>>,
    pub drive_registry:
        Option<std::sync::Arc<std::sync::Mutex<hotsheet_aitools::ConnectionRegistry>>>,
    /// `(url, secret)` set as `HOTSHEET_SERVER`/`HOTSHEET_SECRET` in a driven tool's env.
    pub server_env: Option<(String, String)>,
    /// Best-effort activity persistence + live broadcast supplied by the server host.
    pub activity_sink: Option<ActivitySink>,
    /// Bounded raw turn events for the client transcript/replay stream.
    pub turn_sink: Option<TurnSink>,
    /// Told the store a driven turn's usage was just recorded in, so the host moves that
    /// store's live tokens per minute now (HS2-P37AH7, [`live_state_usage_sink`]).
    pub usage_sink: Option<UsageSink>,
    /// Told how each driven turn ended, so a typed limit failure becomes a tool capacity
    /// signal (HS2-86MK1Y, [`live_state_limit_sink`]).
    pub limit_sink: Option<LimitSink>,
    /// Per-ticket tool session ids retained across Continued work passes, with the session's
    /// cumulative cost after its last pass (the next pass's cost baseline, HS2-4JPDJA).
    pub worker_sessions:
        Option<std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, WorkerSession>>>>,
    /// Durable isolated homes keyed per ticket, so a fresh SafeTrigger can resume Codex.
    pub persistent_home_root: Option<std::path::PathBuf>,
    /// Where to find the driven tool's plugin: the server's own search roots, so the loop
    /// starts the tools the server discovered (as sync repair and private turns do). `None`
    /// uses the installed machine plugin directory.
    pub plugin_dirs: Option<Vec<std::path::PathBuf>>,
    /// The server's packaged `ai_drive` route (HS2-FDNC72); `None` drives natively.
    pub ai_drive: Option<hotsheet_aitools::ai_drive_plugin::AiDriveRoute>,
}

/// Called with the store a driven turn's usage was recorded in (HS2-P37AH7) and the
/// recorded event (HS2-XFMKHQ).
pub type UsageSink = std::sync::Arc<
    dyn Fn(&FsStore, &hotsheet_ticketing::metrics::UsageEvent) + Send + Sync + 'static,
>;

/// The server host's [`UsageSink`]: the recorded store's live state (tokens per minute)
/// rebuilds and pushes now instead of at the next unrelated refresh (HS2-P37AH7), and the
/// turn is a usage signal for its tool's capacity (HS2-XFMKHQ; a driven turn has no
/// terminal, so it is unattributed).
pub fn live_state_usage_sink(state: &crate::AppState) -> UsageSink {
    let state = state.clone();
    std::sync::Arc::new(move |store, event| {
        // A driven turn's recorded usage is progress (HS2-PPZQX9).
        let store = crate::multistore::store_url_id(store);
        crate::notification_router::note_usage_progress(&state, &store);
        crate::live_state::touch(&state, &store);
        crate::tool_capacity_signals::usage_appended(&state, None, [event]);
    })
}

/// Called with the driven tool's id and how its turn ended (HS2-86MK1Y).
pub type LimitSink =
    std::sync::Arc<dyn Fn(&str, &hotsheet_aitools::DoneReason) + Send + Sync + 'static>;

/// The server host's [`LimitSink`]: a driven turn that failed with a typed limit is a
/// limit signal for its tool's capacity (HS2-86MK1Y), and a completed turn of a tool that
/// reports limits but no usage confirms its recovery (HS2-WTSYQJ); both unattributed like
/// driven usage, because a driven turn has no terminal or hosted session.
pub fn live_state_limit_sink(state: &crate::AppState) -> LimitSink {
    let state = state.clone();
    std::sync::Arc::new(move |tool, done| {
        // HS2-JM0GVB: a usage limit also reads the tool's reset time once.
        crate::tool_capacity_signals::record_driven_outcome(&state, tool, done);
    })
}

/// Record one driven turn's usage in its ticket's store (cost filled from the price table
/// when the tool reported none), then tell the host. Best-effort: metrics never fail a drive.
fn record_turn_usage(
    ctx: &LiveDriveCtx,
    store: &FsStore,
    event: hotsheet_ticketing::metrics::UsageEvent,
) {
    let event = hotsheet_ticketing::metrics::price_event(store, event);
    match hotsheet_ticketing::metrics::record(store, &event) {
        Ok(()) => {
            if let Some(sink) = &ctx.usage_sink {
                sink(store, &event);
            }
        }
        Err(error) => tracing::warn!(%error, "recording driven turn usage failed"),
    }
}

pub type ActivitySink =
    std::sync::Arc<dyn Fn(&FsStore, hotsheet_ticketing::ActivityEvent) + Send + Sync + 'static>;
pub type TurnSink = std::sync::Arc<
    dyn Fn(&FsStore, &str, &str, Option<String>, Option<&str>, crate::turn_stream::ClientTurnEvent)
        + Send
        + Sync
        + 'static,
>;

pub fn live_drive(
    tool: String,
    prompt: String,
    ctx: LiveDriveCtx,
) -> impl Fn(&FsStore, &hotsheet_model::Ulid) -> WorkOutcome + Send + 'static {
    move |store, id| {
        drive_one_ticket(store, id, &tool, &prompt, &ctx).unwrap_or(WorkOutcome::Failed)
    }
}

/// Registers a driven connection on the shared registry for its lifetime, removing it on
/// drop — so `GET /connections` shows exactly what's in flight (HS2-TCV3BF).
struct DriveGuard {
    registry: std::sync::Arc<std::sync::Mutex<hotsheet_aitools::ConnectionRegistry>>,
    id: String,
}

impl Drop for DriveGuard {
    fn drop(&mut self) {
        {
            let mut r = self.registry.lock_or_recover();
            r.unregister(&self.id);
        }
    }
}

fn drive_one_ticket(
    store: &FsStore,
    id: &hotsheet_model::Ulid,
    tool: &str,
    prompt: &str,
    ctx: &LiveDriveCtx,
) -> anyhow::Result<WorkOutcome> {
    use hotsheet_aitools::{ConnectionRegistry, prepare_trigger_with_home};
    hotsheet_ai_drive::install();
    let before = store.read_ticket(id)?;
    let ticket_slug = before.slug.clone();
    // Inject the server's URL+secret so a driven tool's permission hook can reach the
    // route-back (HS2-XCTAHM); without it the hook defers to the tool's own flow.
    let envs = match &ctx.server_env {
        Some((url, secret)) => vec![
            format!("HOTSHEET_SERVER={url}"),
            format!("HOTSHEET_SECRET={secret}"),
            format!("HOTSHEET_PROJECT={}", store.root().display()),
            format!(
                "HOTSHEET_PERMISSION_PROJECT=unregistered:{}",
                store.root().display()
            ),
        ],
        None => Vec::new(),
    };
    let session_key = worker_session_key(store, id);
    let retained = worker_session(ctx, &session_key);
    let resume = retained.as_ref().map(|session| session.session_id.clone());
    let cost_baseline = retained.and_then(|session| session.cost_usd);
    let persistent_home = worker_home(ctx, &session_key);
    // Fresh drive handle per pass, but a stable isolated home/session for this ticket.
    let mut safe = prepare_trigger_with_home(
        store.root(),
        tool,
        hotsheet_aitools::TriggerOptions {
            envs,
            journal_home: ctx.journal_home.clone(),
            persistent_tool_home: persistent_home,
            plugin_dirs: ctx.plugin_dirs.clone(),
            ai_drive: ctx.ai_drive.clone(),
            ..hotsheet_aitools::TriggerOptions::default()
        },
    )?;
    // Attach the server's permission bridge so a driven codex's approvals block for a human
    // answering over POST /permissions instead of being declined (HS2-Q1F6HV, HS2-0G1FP6).
    if let Some(bridge) = &ctx.permission_bridge {
        safe = safe.with_permission_bridge(bridge.clone());
    }
    let mut registry = ConnectionRegistry::new(30_000);
    let conn = format!("srv-{id}");
    // Advertise this ticket as being driven on the SHARED registry (GET /connections), busy
    // for the turn; the guard removes it when the turn ends (HS2-TCV3BF).
    let _guard = ctx.drive_registry.clone().map(|reg| {
        {
            let mut r = reg.lock_or_recover();
            r.register(hotsheet_aitools::Connection {
                id: conn.clone(),
                project: store.root().display().to_string(),
                tool: tool.to_string(),
                role: hotsheet_aitools::Role::Worker,
                transport: hotsheet_aitools::Transport::AppServer,
                pid: None,
                started_at_ms: crate::now_ms(),
            });
            r.note_activity(&conn, crate::now_ms());
        }
        DriveGuard {
            registry: reg,
            id: conn.clone(),
        }
    });
    emit_coarse_activity(
        ctx,
        store,
        id,
        tool,
        &conn,
        hotsheet_ticketing::ActivityKind::TurnStart,
        serde_json::Value::Null,
    );
    // Capture usage for ticket metrics and project the bounded raw stream for clients.
    let mut usage: Option<hotsheet_aitools::Usage> = None;
    let mut turn_guard = crate::turn_stream::TurnStreamGuard::default();
    // One id per driven turn so clients correlate its stream events (HS2-14X4AF).
    let turn_id = hotsheet_model::Ulid::new().to_string();
    let turn = safe.run_turn(
        prompt,
        resume
            .as_deref()
            .map(|session_id| hotsheet_aitools::ResumeSession {
                session_id,
                cost_baseline_usd: cost_baseline,
            }),
        true,
        conn.clone(),
        &mut registry,
        &mut |ev| {
            if let Some(sink) = &ctx.turn_sink {
                for event in turn_guard.observe(ev) {
                    sink(
                        store,
                        &conn,
                        tool,
                        Some(ticket_slug.clone()),
                        Some(&turn_id),
                        event,
                    );
                }
            }
            match ev {
                hotsheet_aitools::TurnEvent::Usage(u) => usage = Some(u.clone()),
                hotsheet_aitools::TurnEvent::PermissionAsked(req) => emit_coarse_activity(
                    ctx,
                    store,
                    id,
                    tool,
                    &conn,
                    hotsheet_ticketing::ActivityKind::Permission,
                    serde_json::json!({ "name": req.tool, "text": req.summary }),
                ),
                hotsheet_aitools::TurnEvent::NativeActivity { source, payload } => {
                    emit_native_activity(ctx, store, id, tool, &conn, source, payload)
                }
                _ => {}
            }
        },
    );
    let done = match turn {
        Ok(done) => done,
        Err(error) => {
            if let Some(sink) = &ctx.turn_sink {
                for event in turn_guard.transport_failed(&error.to_string()) {
                    sink(
                        store,
                        &conn,
                        tool,
                        Some(ticket_slug.clone()),
                        Some(&turn_id),
                        event,
                    );
                }
            }
            emit_coarse_activity(
                ctx,
                store,
                id,
                tool,
                &conn,
                hotsheet_ticketing::ActivityKind::TurnEnd,
                serde_json::json!({ "reason": "failed", "error": error.to_string() }),
            );
            return Err(error);
        }
    };
    if let Some(session_id) = done.session_id.clone() {
        remember_worker_session(ctx, session_key, session_id, done.session_cost_usd);
    }
    let done = done.reason;
    if let Some(sink) = &ctx.limit_sink {
        sink(tool, &done);
    }
    emit_coarse_activity(
        ctx,
        store,
        id,
        tool,
        &conn,
        hotsheet_ticketing::ActivityKind::TurnEnd,
        serde_json::json!({ "reason": format!("{done:?}") }),
    );
    // Record the turn's usage attributed to this ticket (cost filled from the price table
    // when the tool didn't report one). Best-effort — never fail the drive over metrics.
    if let Some(u) = usage {
        let event = hotsheet_ticketing::metrics::UsageEvent {
            ts: crate::now().as_str().to_string(),
            tool: tool.to_string(),
            model: u.model,
            tokens_in: u.tokens_in,
            tokens_out: u.tokens_out,
            cache_read_tokens: u.cache_read_in,
            // A tool-reported cost when present; else record_priced fills from the table.
            cost_usd: u.cost_usd,
            ticket: Some(id.to_string()),
            session: Some(conn),
        };
        record_turn_usage(ctx, store, event);
    }
    let after = store.read_ticket(id)?;
    let progressed = after.updated_at != before.updated_at;
    Ok(outcome_from_turn(
        done,
        hotsheet_ticketing::ops::is_open(&after),
        progressed,
    ))
}

fn worker_session_key(store: &FsStore, id: &hotsheet_model::Ulid) -> String {
    format!("{}:{id}", crate::multistore::store_url_id(store))
}

/// A ticket's retained tool session.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkerSession {
    pub session_id: String,
    /// The session's cumulative cost after its last pass (HS2-4JPDJA).
    pub cost_usd: Option<f64>,
}

fn worker_session(ctx: &LiveDriveCtx, key: &str) -> Option<WorkerSession> {
    ctx.worker_sessions
        .as_ref()
        .and_then(|sessions| sessions.lock_or_recover().get(key).cloned())
}

#[cfg(test)]
fn worker_resume(ctx: &LiveDriveCtx, key: &str) -> Option<String> {
    worker_session(ctx, key).map(|session| session.session_id)
}

fn remember_worker_session(
    ctx: &LiveDriveCtx,
    key: String,
    session_id: String,
    cost_usd: Option<f64>,
) {
    if let Some(sessions) = &ctx.worker_sessions {
        let mut sessions = sessions.lock_or_recover();
        // A pass that reported no cost keeps the same session's last recorded total.
        let cost_usd = cost_usd.or_else(|| {
            sessions
                .get(&key)
                .filter(|previous| previous.session_id == session_id)
                .and_then(|previous| previous.cost_usd)
        });
        sessions.insert(
            key,
            WorkerSession {
                session_id,
                cost_usd,
            },
        );
    }
}

fn worker_home(ctx: &LiveDriveCtx, key: &str) -> Option<std::path::PathBuf> {
    ctx.persistent_home_root.as_ref().map(|root| {
        let home_id = &hotsheet_index::hash_bytes(key.as_bytes())[..16];
        root.join(home_id)
    })
}

fn emit_coarse_activity(
    ctx: &LiveDriveCtx,
    store: &FsStore,
    ticket: &hotsheet_model::Ulid,
    tool: &str,
    session: &str,
    kind: hotsheet_ticketing::ActivityKind,
    detail: serde_json::Value,
) {
    let Some(sink) = &ctx.activity_sink else {
        return;
    };
    let mut event = hotsheet_ticketing::ActivityEvent::new(
        hotsheet_model::Ulid::new().to_string(),
        crate::now().as_str().to_string(),
        tool,
        kind,
        detail,
    );
    event.project = Some(crate::multistore::store_url_id(store));
    event.ticket = Some(ticket.to_string());
    event.session = Some(session.to_string());
    sink(store, event);
}

/// Map one transport-captured native payload through its declared activity adapter, then
/// add the live drive's authoritative project/ticket/session attribution before sending it
/// to the same persistence+broadcast sink as coarse events. Unknown sources/items degrade
/// to no event; they never fail the driven turn.
fn emit_native_activity(
    ctx: &LiveDriveCtx,
    store: &FsStore,
    ticket: &hotsheet_model::Ulid,
    tool: &str,
    session: &str,
    source: &str,
    payload: &serde_json::Value,
) {
    let Some(sink) = &ctx.activity_sink else {
        return;
    };
    let id = hotsheet_model::Ulid::new().to_string();
    let ts = crate::now().as_str().to_string();
    let mut event = match source {
        "codex-transcript" => hotsheet_ticketing::activity::codex_activity(payload, &id, &ts),
        "claude-hooks" => hotsheet_ticketing::activity::claude_activity(payload, &id, &ts),
        _ => None,
    };
    let Some(event) = event.as_mut() else {
        return;
    };
    event.tool = tool.to_string();
    event.project = Some(crate::multistore::store_url_id(store));
    event.ticket = Some(ticket.to_string());
    event.session = Some(session.to_string());
    sink(store, event.clone());
}

/// Keeps the driving-loop thread alive; **dropping it stops the loop** after its current
/// pass (the thread observes the disconnected channel). Inert when the loop is disabled.
pub struct DistWorkHandle {
    _stop: Option<std::sync::mpsc::Sender<()>>,
}

/// Spawn the server-hosted driving loop with an injected `drive`. Disabled config → an
/// inert handle and no thread (the default; a server drives tools only when opted in).
/// The thread runs [`work_pass`] every `interval`; the `drive` spawns the real tool in
/// production (a `live::run_trigger` closure) or a fake in tests. Dropping the returned
/// handle stops the loop.
pub fn spawn_dist_work_loop<D>(
    state: AppState,
    cfg: DistWorkConfig,
    interval: Duration,
    drive: D,
) -> DistWorkHandle
where
    D: Fn(&FsStore, &hotsheet_model::Ulid) -> WorkOutcome + Send + 'static,
{
    if !cfg.enabled {
        return DistWorkHandle { _stop: None };
    }
    // Drop-to-stop: the handle holds the sender; the thread's `recv_timeout` returns
    // `Disconnected` once it's dropped (mirrors the sync loop's shape).
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || run(state, cfg, interval, rx, drive));
    DistWorkHandle { _stop: Some(tx) }
}

fn run<D>(state: AppState, cfg: DistWorkConfig, interval: Duration, rx: Receiver<()>, drive: D)
where
    D: Fn(&FsStore, &hotsheet_model::Ulid) -> WorkOutcome,
{
    loop {
        let now = crate::now();
        let _ = work_pass(&state, &cfg, &now, &drive);
        match rx.recv_timeout(interval) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_aitools::DoneReason;
    use hotsheet_model::Ulid;
    use hotsheet_ticketing::ops::{NewTicket, create};
    use hotsheet_ticketing::{FsStore, StoreMetadata};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn outcome_mapping_covers_done_open_and_progress() {
        // A completed turn that closed/left the open set → the ticket is done.
        assert_eq!(
            outcome_from_turn(DoneReason::Completed, false, true),
            WorkOutcome::Completed
        );
        // Completed but still open + it changed → more turns to go (keep the lease).
        assert_eq!(
            outcome_from_turn(DoneReason::Completed, true, true),
            WorkOutcome::Continued
        );
        // Completed, still open, and nothing changed → stall guard: release for retry.
        assert_eq!(
            outcome_from_turn(DoneReason::Completed, true, false),
            WorkOutcome::Failed
        );
        // A failed / interrupted turn always releases.
        assert_eq!(
            outcome_from_turn(
                DoneReason::Failed {
                    exit_code: 1,
                    message: None,
                    error_type: None,
                    provider_limit: None,
                },
                false,
                true
            ),
            WorkOutcome::Failed
        );
        assert_eq!(
            outcome_from_turn(DoneReason::Interrupted, false, true),
            WorkOutcome::Failed
        );
    }

    #[test]
    fn continued_worker_pass_reuses_ticket_session_and_home() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let id = Ulid::new();
        let sessions = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let ctx = LiveDriveCtx {
            worker_sessions: Some(sessions),
            persistent_home_root: Some(dir.path().join("worker-homes")),
            ..LiveDriveCtx::default()
        };
        let key = worker_session_key(&store, &id);
        let home = worker_home(&ctx, &key).unwrap();
        assert_eq!(worker_resume(&ctx, &key), None);

        remember_worker_session(&ctx, key.clone(), "thread-continued".into(), Some(0.25));

        assert_eq!(
            worker_resume(&ctx, &key).as_deref(),
            Some("thread-continued")
        );
        // HS2-4JPDJA: the next pass's cost baseline survives a cost-less pass on the same
        // session and resets for a different session.
        remember_worker_session(&ctx, key.clone(), "thread-continued".into(), None);
        assert_eq!(worker_session(&ctx, &key).unwrap().cost_usd, Some(0.25));
        remember_worker_session(&ctx, key.clone(), "thread-new".into(), None);
        assert_eq!(worker_session(&ctx, &key).unwrap().cost_usd, None);
        remember_worker_session(&ctx, key.clone(), "thread-continued".into(), Some(0.25));
        assert_eq!(worker_home(&ctx, &key).unwrap(), home);
        assert_ne!(
            worker_home(&ctx, &worker_session_key(&store, &Ulid::new())).unwrap(),
            home
        );
    }

    fn usage(tokens_in: u64, tokens_out: u64) -> hotsheet_ticketing::metrics::UsageEvent {
        hotsheet_ticketing::metrics::UsageEvent {
            ts: crate::now().as_str().to_string(),
            tool: "claude".into(),
            model: Some("claude-synthetic".into()),
            tokens_in,
            tokens_out,
            cache_read_tokens: 0,
            cost_usd: Some(0.0),
            ticket: Some(Ulid::new().to_string()),
            session: Some("drive-synthetic".into()),
        }
    }

    /// HS2-P37AH7: the sink hears each recorded turn once, with the ticket's own store.
    #[test]
    fn hs2_p37ah7_recorded_turn_usage_tells_the_usage_sink_its_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path().join("t.hs2"), &StoreMetadata::new("HS")).unwrap();
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink_heard = heard.clone();
        let ctx = LiveDriveCtx {
            usage_sink: Some(std::sync::Arc::new(move |store: &FsStore, _| {
                sink_heard.lock().unwrap().push(store.root().to_path_buf());
            })),
            ..LiveDriveCtx::default()
        };
        record_turn_usage(&ctx, &store, usage(120, 7));
        assert_eq!(*heard.lock().unwrap(), [store.root().to_path_buf()]);
        let recorded = hotsheet_ticketing::metrics::read_raw(&store).unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!((recorded[0].tokens_in, recorded[0].tokens_out), (120, 7));
        // A loop without a host sink still records.
        record_turn_usage(&LiveDriveCtx::default(), &store, usage(1, 1));
        assert_eq!(
            hotsheet_ticketing::metrics::read_raw(&store).unwrap().len(),
            2
        );
        assert_eq!(heard.lock().unwrap().len(), 1);
    }

    /// HS2-P37AH7: through the host's sink, a driven turn's usage moves the store's live
    /// tokens per minute without waiting for an unrelated refresh.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_p37ah7_driven_turn_usage_moves_the_store_live_tokens_per_minute() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path().join("t.hs2"), &StoreMetadata::new("HS")).unwrap();
        let store_id = crate::multistore::store_url_id(&store);
        let state = crate::AppState::new(store.clone(), SECRET.into())
            .unwrap()
            .with_machine_home(dir.path().join("machine-home"));
        let mut events = state.subscribe();
        let ctx = LiveDriveCtx {
            usage_sink: Some(live_state_usage_sink(&state)),
            ..LiveDriveCtx::default()
        };
        record_turn_usage(&ctx, &store, usage(300, 33));
        let live = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let event = events.recv().await.expect("change bus open");
                if event.kind != "live_state" || event.store != store_id {
                    continue;
                }
                let live = serde_json::to_value(event.live.expect("a snapshot")).unwrap();
                let minutes = live["rates"]["tokens"]["minutes"].as_array().cloned();
                if minutes.is_some_and(|minutes| minutes.iter().any(|m| m["tokens"] == 333)) {
                    return live;
                }
            }
        })
        .await
        .expect("the store's live tokens per minute moved");
        assert_eq!(live["store"], store_id);
        // HS2-XFMKHQ: the same sink makes the driven turn an unattributed usage signal.
        let entries = hotsheet_ticketing::orchestration::ToolCapacityRegistry::new(
            &dir.path().join("machine-home"),
        )
        .entries()
        .unwrap();
        let claude = entries
            .iter()
            .find(|entry| entry.tool == "claude")
            .expect("the turn reached tool capacity");
        assert_eq!(claude.account, None);
        assert!(claude.last_ok_at_ms.is_some());
    }

    /// HS2-86MK1Y: through the host's limit sink, a driven turn's typed limit failure
    /// limits its tool in this machine's capacity registry, unattributed and without its
    /// message; other endings record nothing.
    #[test]
    fn hs2_86mk1y_the_limit_sink_records_a_driven_limit_failure() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path().join("t.hs2"), &StoreMetadata::new("HS")).unwrap();
        let home = dir.path().join("machine-home");
        let state = crate::AppState::new(store, SECRET.into())
            .unwrap()
            .with_machine_home(home.clone());
        let sink = live_state_limit_sink(&state);
        let entries = || {
            hotsheet_ticketing::orchestration::ToolCapacityRegistry::new(&home)
                .entries()
                .unwrap()
        };
        // A tool that reports usage confirms recovery through it, not here.
        sink("claude", &DoneReason::Completed);
        sink(
            "antigravity",
            &DoneReason::Failed {
                exit_code: 3,
                message: Some("Timed out.".into()),
                error_type: None,
                provider_limit: None,
            },
        );
        assert!(entries().is_empty(), "no limit, no signal");
        sink(
            "antigravity",
            &DoneReason::Failed {
                exit_code: 3,
                message: Some("Synthetic quota message.".into()),
                error_type: Some("usage_limit_exceeded".into()),
                provider_limit: None,
            },
        );
        let entries = entries();
        let antigravity = entries
            .iter()
            .find(|entry| entry.tool == "antigravity")
            .expect("the limit reached tool capacity");
        assert_eq!(antigravity.account, None);
        assert!(antigravity.limit.is_some());
        // HS2-WTSYQJ: Antigravity reports limits but no usage, so its next completed
        // driven turn is the recovery that ends the backoff.
        sink("antigravity", &DoneReason::Completed);
        let recovered = hotsheet_ticketing::orchestration::ToolCapacityRegistry::new(&home)
            .entries()
            .unwrap()
            .into_iter()
            .find(|entry| entry.tool == "antigravity")
            .unwrap();
        assert!(recovered.limit.is_none(), "{recovered:?}");
        assert!(recovered.last_ok_at_ms.is_some());
        assert_eq!(recovered.consecutive_limits, 0);
        let stored = std::fs::read_dir(&home)
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap_or_default())
            .collect::<String>();
        assert!(!stored.contains("Synthetic quota message"));
    }

    /// HS2-JM0GVB: a driven usage limit of a tool that declares a usage query reads it
    /// once in the background and records the spent bucket's reset; a rate limit, a
    /// completed turn and an unanswered query never change the backoff.
    #[test]
    fn hs2_jm0gvb_a_usage_limit_reads_the_reset_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path().join("t.hs2"), &StoreMetadata::new("HS")).unwrap();
        let home = dir.path().join("machine-home");
        let state = crate::AppState::new(store, SECRET.into())
            .unwrap()
            .with_machine_home(home.clone());
        let entry = || {
            hotsheet_ticketing::orchestration::ToolCapacityRegistry::new(&home)
                .entries()
                .unwrap()
                .into_iter()
                .find(|entry| entry.tool == "antigravity")
        };
        let failed = |error_type: &str| DoneReason::Failed {
            exit_code: 3,
            message: Some("Synthetic.".into()),
            error_type: Some(error_type.into()),
            provider_limit: None,
        };
        let at = time::OffsetDateTime::now_utc()
            .replace_nanosecond(0)
            .unwrap();
        let reset = at + time::Duration::days(6);
        let queries = std::sync::Arc::new(AtomicUsize::new(0));
        let query = |answer: Option<time::OffsetDateTime>| {
            let queries = queries.clone();
            move |drive: &hotsheet_plugins::DriveSpec, limited: time::OffsetDateTime| {
                assert_eq!(
                    drive.usage_query_args,
                    ["-p", "/usage", "--output-format", "json"]
                );
                assert_eq!(limited, at);
                queries.fetch_add(1, Ordering::SeqCst);
                answer
            }
        };
        // A rate limit and a completed turn ask nothing.
        for done in [failed("rate_limit"), DoneReason::Completed] {
            assert!(
                crate::tool_capacity_signals::record_driven_outcome_with(
                    &state,
                    "antigravity",
                    &done,
                    at,
                    query(Some(reset))
                )
                .is_none()
            );
        }
        assert_eq!(queries.load(Ordering::SeqCst), 0);
        // A usage limit: the guessed backoff first, then the reported reset.
        let later = at + time::Duration::minutes(1);
        let query_later = {
            let queries = queries.clone();
            move |_: &hotsheet_plugins::DriveSpec, _| {
                queries.fetch_add(1, Ordering::SeqCst);
                Some(reset)
            }
        };
        crate::tool_capacity_signals::record_driven_outcome_with(
            &state,
            "antigravity",
            &failed("usage_limit_exceeded"),
            later,
            query_later,
        )
        .expect("the query starts")
        .join()
        .unwrap();
        assert_eq!(queries.load(Ordering::SeqCst), 1, "asked exactly once");
        let limited = entry().unwrap().limit.unwrap();
        assert!(limited.reset_reported);
        assert_eq!(
            limited.until_ms,
            u64::try_from(reset.unix_timestamp() * 1000).unwrap()
        );
        // An unanswered query keeps the backoff.
        let quiet = crate::AppState::new(
            FsStore::init_git(dir.path().join("q.hs2"), &StoreMetadata::new("HS")).unwrap(),
            SECRET.into(),
        )
        .unwrap()
        .with_machine_home(dir.path().join("quiet-home"));
        crate::tool_capacity_signals::record_driven_outcome_with(
            &quiet,
            "antigravity",
            &failed("usage_limit_exceeded"),
            at,
            query(None),
        )
        .unwrap()
        .join()
        .unwrap();
        let guessed = hotsheet_ticketing::orchestration::ToolCapacityRegistry::new(
            &dir.path().join("quiet-home"),
        )
        .entries()
        .unwrap()
        .into_iter()
        .find(|entry| entry.tool == "antigravity")
        .unwrap()
        .limit
        .unwrap();
        assert!(!guessed.reset_reported);
    }

    const SECRET: &str = "test-secret";

    fn ts(s: &str) -> Timestamp {
        Timestamp::new(format!("2026-08-22T00:00:{s}Z"))
    }

    fn git(args: &[&str]) {
        assert!(
            hotsheet_ticketing::git::command()
                .args(args)
                .status()
                .unwrap()
                .success(),
            "git {args:?}"
        );
    }

    /// A store that is a clone of a fresh bare remote, seeded with `n` Up Next tickets.
    /// Returns the temp dir (kept alive) + the clone's path.
    fn store_with_remote(root: &Path, n: usize) -> std::path::PathBuf {
        let bare = root.join("remote.git");
        let base = root.join("base");
        git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        git(&["init", "-q", "-b", "main", base.to_str().unwrap()]);
        let base_store = FsStore::init_git(&base, &StoreMetadata::new("HS")).unwrap();
        for i in 0..n {
            create(
                &base_store,
                Ulid::new(),
                "HS",
                ts("00"),
                NewTicket {
                    title: format!("t-{i}"),
                    up_next: true,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        git(&[
            "-C",
            base.to_str().unwrap(),
            "remote",
            "add",
            "origin",
            bare.to_str().unwrap(),
        ]);
        git(&[
            "-C",
            base.to_str().unwrap(),
            "push",
            "-q",
            "-u",
            "origin",
            "main",
        ]);
        let clone = root.join("clone");
        git(&[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            clone.to_str().unwrap(),
        ]);
        clone
    }

    /// A local-only store (no remote) with an Up Next ticket.
    fn local_store(root: &Path) -> std::path::PathBuf {
        let s = FsStore::init_git(root, &StoreMetadata::new("LO")).unwrap();
        create(
            &s,
            Ulid::new(),
            "LO",
            ts("00"),
            NewTicket {
                title: "local".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        root.to_path_buf()
    }

    #[test]
    fn pass_drives_remote_stores_and_skips_local_only() {
        let dir = tempfile::tempdir().unwrap();
        // Primary store: a clone with a remote + two Up Next tickets.
        let remote_clone = store_with_remote(&dir.path().join("r"), 2);
        let state = AppState::new(FsStore::open(&remote_clone).unwrap(), SECRET.into()).unwrap();
        // A second hosted store: local-only (no remote).
        let local = local_store(&dir.path().join("l"));
        state.host_store(FsStore::open(&local).unwrap()).unwrap();

        let calls = AtomicUsize::new(0);
        let drive = |_s: &FsStore, _id: &Ulid| {
            calls.fetch_add(1, Ordering::SeqCst);
            WorkOutcome::Completed
        };

        let cfg = DistWorkConfig {
            enabled: true,
            max_in_flight: 8,
            ..Default::default()
        };
        let now = ts("10");
        let passes = work_pass(&state, &cfg, &now, &drive);

        // Exactly one ticket driven (the remote store's top); the local-only store skipped.
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one ticket driven");
        let worked = passes
            .iter()
            .filter(|(_, p)| matches!(p, StorePass::Worked(_, _)))
            .count();
        let skipped = passes
            .iter()
            .filter(|(_, p)| *p == StorePass::Skipped)
            .count();
        assert_eq!(worked, 1, "the remote store drove one ticket");
        assert_eq!(skipped, 1, "the local-only store was skipped (NoRemote)");
    }

    #[test]
    fn max_in_flight_caps_driven_tickets_across_stores() {
        let dir = tempfile::tempdir().unwrap();
        // Two independent remote stores, each with a queue.
        let c1 = store_with_remote(&dir.path().join("a"), 2);
        let c2 = store_with_remote(&dir.path().join("b"), 2);
        let state = AppState::new(FsStore::open(&c1).unwrap(), SECRET.into()).unwrap();
        state.host_store(FsStore::open(&c2).unwrap()).unwrap();

        let calls = AtomicUsize::new(0);
        let drive = |_s: &FsStore, _id: &Ulid| {
            calls.fetch_add(1, Ordering::SeqCst);
            WorkOutcome::Completed
        };
        // Bound of 1: even with two ready stores, only one ticket is driven this pass.
        let cfg = DistWorkConfig {
            enabled: true,
            max_in_flight: 1,
            ..Default::default()
        };
        let now = ts("10");
        let passes = work_pass(&state, &cfg, &now, &drive);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "in-flight bound honored");
        assert_eq!(
            passes
                .iter()
                .filter(|(_, p)| matches!(p, StorePass::Worked(_, _)))
                .count(),
            1
        );
    }

    #[test]
    fn participation_only_filters_by_store_id() {
        let dir = tempfile::tempdir().unwrap();
        let clone = store_with_remote(&dir.path().join("r"), 1);
        let store = FsStore::open(&clone).unwrap();
        let state = AppState::new(store.clone(), SECRET.into()).unwrap();
        let primary_id = crate::multistore::store_url_id(&store);

        // Participation set that does NOT include the primary → it's skipped, never driven.
        let cfg = DistWorkConfig {
            enabled: true,
            participation: Participation::Only(HashSet::from(["nonexistent".to_string()])),
            ..Default::default()
        };
        let calls = AtomicUsize::new(0);
        let drive = |_s: &FsStore, _id: &Ulid| {
            calls.fetch_add(1, Ordering::SeqCst);
            WorkOutcome::Completed
        };
        let passes = work_pass(&state, &cfg, &ts("10"), &drive);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "non-participating → no drive"
        );
        assert_eq!(passes, vec![(primary_id, StorePass::Skipped)]);
    }

    #[test]
    fn disabled_config_spawns_no_thread() {
        let dir = tempfile::tempdir().unwrap();
        let clone = store_with_remote(&dir.path().join("r"), 1);
        let state = AppState::new(FsStore::open(&clone).unwrap(), SECRET.into()).unwrap();
        // Default is disabled → an inert handle, and the drive is never invoked.
        let _h = spawn_dist_work_loop(
            state,
            DistWorkConfig::default(),
            DEFAULT_INTERVAL,
            |_s: &FsStore, _id: &Ulid| WorkOutcome::Completed,
        );
        // Nothing to assert beyond "it returned without spawning work"; the type-level
        // guarantee is that a disabled loop takes the early return before std::thread::spawn.
    }

    #[test]
    fn coarse_activity_is_attributed_and_sent_without_a_live_tool() {
        let dir = tempfile::tempdir().unwrap();
        let store =
            FsStore::init_git(dir.path(), &hotsheet_ticketing::StoreMetadata::new("HS")).unwrap();
        let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink_events = captured.clone();
        let ctx = LiveDriveCtx {
            activity_sink: Some(std::sync::Arc::new(move |_store, event| {
                sink_events.lock_or_recover().push(event);
            })),
            ..Default::default()
        };
        let ticket = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();

        emit_coarse_activity(
            &ctx,
            &store,
            &ticket,
            "codex",
            "srv-test",
            hotsheet_ticketing::ActivityKind::Permission,
            serde_json::json!({"name": "shell"}),
        );

        let events = captured.lock_or_recover();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].tool, "codex");
        assert_eq!(events[0].ticket, Some(ticket.to_string()));
        assert_eq!(events[0].session.as_deref(), Some("srv-test"));
        assert_eq!(events[0].kind, hotsheet_ticketing::ActivityKind::Permission);
        assert_eq!(events[0].detail["name"], "shell");
    }

    #[test]
    fn native_activity_maps_and_reuses_the_attributed_live_sink() {
        let dir = tempfile::tempdir().unwrap();
        let store =
            FsStore::init_git(dir.path(), &hotsheet_ticketing::StoreMetadata::new("HS")).unwrap();
        let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink_events = captured.clone();
        let ctx = LiveDriveCtx {
            activity_sink: Some(std::sync::Arc::new(move |_store, event| {
                sink_events.lock_or_recover().push(event);
            })),
            ..Default::default()
        };
        let ticket = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();

        emit_native_activity(
            &ctx,
            &store,
            &ticket,
            "codex",
            "srv-test",
            "codex-transcript",
            &serde_json::json!({"type":"commandExecution","command":"cargo test"}),
        );
        emit_native_activity(
            &ctx,
            &store,
            &ticket,
            "claude",
            "srv-test",
            "claude-hooks",
            &serde_json::json!({
                "hook_event_name":"PreToolUse",
                "tool_name":"Edit",
                "tool_input":{"file_path":"src/main.rs"},
                "session_id":"native-session"
            }),
        );
        emit_native_activity(
            &ctx,
            &store,
            &ticket,
            "unknown",
            "srv-test",
            "unsupported-source",
            &serde_json::json!({}),
        );

        let events = captured.lock_or_recover();
        assert_eq!(events.len(), 2, "unknown native sources are ignored");
        assert_eq!(events[0].tool, "codex");
        assert_eq!(
            events[0].project,
            Some(crate::multistore::store_url_id(&store))
        );
        assert_eq!(events[0].ticket, Some(ticket.to_string()));
        assert_eq!(events[0].session.as_deref(), Some("srv-test"));
        assert_eq!(events[0].kind, hotsheet_ticketing::ActivityKind::Command);
        assert_eq!(events[0].detail["command"], "cargo test");
        assert_eq!(events[1].tool, "claude");
        assert_eq!(events[1].kind, hotsheet_ticketing::ActivityKind::Edit);
        assert_eq!(events[1].detail["path"], "src/main.rs");
        assert_eq!(
            events[1].session.as_deref(),
            Some("srv-test"),
            "the live connection overrides an untrusted native session id"
        );
    }
}
