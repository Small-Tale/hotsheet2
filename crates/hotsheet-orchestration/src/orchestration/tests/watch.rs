//! HS2-7QHWHJ: run events, status and following target changes without polling.
use std::sync::atomic::AtomicBool;

use hotsheet_model::{Status, Ticket};
use hotsheet_ticketing::checkouts::Checkout;
use hotsheet_ticketing::orchestration::{
    AuditOutcome, DenialReason, RunEventKind, RunEventSource, RunState, TargetAction, TargetOpError,
};
use hotsheet_ticketing::remote_servers::TargetReply;
use hotsheet_ticketing::{NewTicket, TicketPatch, ops};
use serde_json::{Value, json};

use super::tickets::{
    Machine, NOW, RemotePeer, bind_and_allow, human, machine, machine_with, op, unsupported, worker,
};
use super::*;

const LEASE: &str = "2030-01-01T00:00:00Z";

/// A host change stream the test drives by hand.
#[derive(Default)]
struct Feed {
    events: Mutex<Vec<TargetTicketEvent>>,
    sessions: Mutex<Vec<TargetSessionEvent>>,
    cursor: AtomicUsize,
    calls: Mutex<Vec<(Option<u64>, u64)>>,
    failing: std::sync::atomic::AtomicBool,
    overflow: std::sync::atomic::AtomicBool,
    /// HS2-XA9DZA: the hosted checkout's remote-tracking refs moved; reported once.
    refs: std::sync::atomic::AtomicBool,
    /// HS2-ESVYQH: the hosted checkout's coordination pool changed; reported once.
    pool: std::sync::atomic::AtomicBool,
    /// HS2-QY5YRN: the hosted checkout's milestones or time zone changed; reported once.
    milestones: std::sync::atomic::AtomicBool,
    /// HS2-VN8PDA: work done on the host while the next request waits.
    during: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}
impl Feed {
    fn push(&self, connection: &str, ticket: &Ticket) {
        self.push_native(connection, &ticket.id.to_string());
    }
    fn invalidate_store(&self, connection: &str) {
        self.push_native(connection, "");
    }
    fn push_native(&self, connection: &str, native: &str) {
        let cursor = self.cursor.fetch_add(1, Ordering::SeqCst) as u64 + 1;
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(TargetTicketEvent {
                cursor,
                connection_id: connection.into(),
                native_id: native.into(),
            });
    }
    /// HS2-257Q2Z: a hosted session ended or finished a turn.
    fn session(&self, session_id: &str) {
        let cursor = self.cursor.fetch_add(1, Ordering::SeqCst) as u64 + 1;
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(TargetSessionEvent {
                cursor,
                session_id: session_id.into(),
            });
    }
    /// HS2-XA9DZA: the hosted checkout pushed.
    fn pushed(&self) {
        self.cursor.fetch_add(1, Ordering::SeqCst);
        self.refs.store(true, Ordering::SeqCst);
    }
    /// HS2-ESVYQH: the hosted checkout's coordination pool changed.
    fn pool_changed(&self) {
        self.cursor.fetch_add(1, Ordering::SeqCst);
        self.pool.store(true, Ordering::SeqCst);
    }
    /// HS2-QY5YRN: the hosted checkout's milestone registry or time zone changed.
    fn milestones_changed(&self) {
        self.cursor.fetch_add(1, Ordering::SeqCst);
        self.milestones.store(true, Ordering::SeqCst);
    }
    fn calls(&self) -> Vec<(Option<u64>, u64)> {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}
impl TargetEvents for Feed {
    fn poll(
        &self,
        _: &Checkout,
        since: Option<u64>,
        wait_ms: u64,
    ) -> Result<TargetEventPage, OrchestrationError> {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((since, wait_ms));
        if self.failing.load(Ordering::SeqCst) {
            return Err(OrchestrationError::TargetOperation(TargetOpError::Failed));
        }
        let during = self
            .during
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(during) = during {
            during();
        }
        let cursor = self.cursor.load(Ordering::SeqCst) as u64;
        Ok(TargetEventPage {
            cursor,
            events: since.map_or_else(Vec::new, |since| {
                self.events
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .filter(|event| event.cursor > since)
                    .cloned()
                    .collect()
            }),
            sessions: since.map_or_else(Vec::new, |since| {
                self.sessions
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .filter(|event| event.cursor > since)
                    .cloned()
                    .collect()
            }),
            overflow: self.overflow.load(Ordering::SeqCst),
            speculation: None,
            remote_refs_changed: since.is_some() && self.refs.swap(false, Ordering::SeqCst),
            handoffs: Vec::new(),
            pool_changed: since.is_some() && self.pool.swap(false, Ordering::SeqCst),
            milestones_changed: since.is_some() && self.milestones.swap(false, Ordering::SeqCst),
        })
    }
}

fn target_ticket(m: &Machine, title: &str) -> Ticket {
    ops::create(
        &m.target_store,
        ulid::Ulid::new(),
        "TGT",
        NOW.into(),
        NewTicket {
            title: title.into(),
            ..Default::default()
        },
    )
    .unwrap()
}
fn dispatch(
    m: &Machine,
    orchestration: &Ticket,
    target: &Ticket,
    operation: &str,
    worker_id: &str,
) -> String {
    let mut rng = Rng(u128::from(operation.len() as u64) * 1000 + 7);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    m.runtime
        .run_dispatch(
            &m.owner.id,
            serde_json::from_value(json!({
                "ticket": {"connection_id": m.owner_connection(), "native_id": orchestration.id.to_string()},
                "target_id": id(1), "connection_id": m.target_connection(),
                "native_id": target.id.to_string(), "operation_id": operation,
                "worker_id": worker_id,
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap()
        .run
        .run_id
}
fn complete(m: &Machine, ticket: &Ticket) {
    ops::update(
        &m.target_store,
        &ticket.id,
        NOW.into(),
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    )
    .unwrap();
}
fn kinds(
    m: &Machine,
    run_id: &str,
) -> Vec<(
    RunEventKind,
    RunEventSource,
    Option<RunState>,
    Option<String>,
)> {
    m.runtime
        .run_events(&m.owner.id, 0, 500, Some(run_id), 0)
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| {
            (
                entry.record.kind,
                entry.record.source,
                entry.record.state,
                entry.record.reason,
            )
        })
        .collect()
}

/// HS2-VN8PDA: a run dispatched while the follower's request waits is matched against
/// the page that request returns. Its claim arrives on that page and is not offered
/// again, so a run list read before the wait left the run queued until some unrelated
/// change; the two-server loop test stayed `queued` for that reason.
#[test]
fn hs2_vn8pda_a_run_dispatched_during_the_wait_is_synced_from_that_page() {
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let orchestration = m.orchestration_ticket("Coordinate");
    let first = target_ticket(&m, "First");
    let second = target_ticket(&m, "Second");
    let run_one = dispatch(&m, &orchestration, &first, "op-1", "worker-a");
    let mut state = WatchState::default();
    let handshake = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(handshake.synced, std::slice::from_ref(&run_one));
    // While the next request waits, a second run is dispatched and its ticket changes.
    let (runtime, owner, owner_connection, target_connection) = (
        m.runtime.clone(),
        m.owner.id.clone(),
        m.owner_connection(),
        m.target_connection(),
    );
    let (during_feed, orchestration_id, second_ticket) =
        (feed.clone(), orchestration.id.to_string(), second.clone());
    let (dispatched, recorded) = std::sync::mpsc::channel();
    *feed
        .during
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(move || {
        let mut rng = Rng(7_007);
        let mut tx = Transaction {
            clock: &Clock,
            rng: &mut rng,
        };
        let run = runtime
            .run_dispatch(
                &owner,
                serde_json::from_value(json!({
                    "ticket": {"connection_id": owner_connection, "native_id": orchestration_id},
                    "target_id": id(1), "connection_id": target_connection,
                    "native_id": second_ticket.id.to_string(), "operation_id": "op-during",
                    "worker_id": "worker-b",
                }))
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap()
            .run
            .run_id;
        during_feed.push(&target_connection, &second_ticket);
        dispatched.send(run).unwrap();
    }));
    let step = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    let run_two = recorded.try_recv().unwrap();
    assert_eq!(step.synced, std::slice::from_ref(&run_two));
    assert!(
        m.runtime
            .run_events(&m.owner.id, 0, 500, Some(&run_two), 0)
            .unwrap()
            .entries
            .iter()
            .any(|entry| entry.record.kind == RunEventKind::Observed),
        "the run dispatched during the wait was never observed"
    );
}

#[test]
fn hs2_7qhwhj_a_watch_is_idle_without_runs_and_syncs_only_changed_tickets() {
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let mut state = WatchState::default();
    // No active run: the target is not contacted at all, however often this is asked.
    for _ in 0..3 {
        assert_eq!(
            m.runtime
                .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx),
            WatchStep::default()
        );
    }
    assert!(feed.calls().is_empty());
    let orchestration = m.orchestration_ticket("Coordinate");
    let first = target_ticket(&m, "First");
    let second = target_ticket(&m, "Second");
    let unrelated = target_ticket(&m, "Not a run");
    let run_one = dispatch(&m, &orchestration, &first, "op-1", "worker-a");
    let run_two = dispatch(&m, &orchestration, &second, "op-22", "worker-b");
    // First contact is a handshake: no backlog, so every run is caught up once.
    let step = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(step.active && !step.failed);
    assert_eq!(step.synced, [run_one.clone(), run_two.clone()]);
    assert_eq!(feed.calls(), [(None, 0)]);
    assert_eq!(state.cursor(), Some(0));
    // Quiet target: one bounded request, nothing synced.
    let quiet = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 60_000, &mut tx);
    assert!(quiet.synced.is_empty());
    assert_eq!(feed.calls()[1], (Some(0), MAX_TARGET_EVENT_WAIT_MS));
    // A change to a ticket no run concerns syncs nothing.
    feed.push(&m.target_connection(), &unrelated);
    feed.push("another-source", &first);
    let other = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(other.synced.is_empty());
    assert_eq!(state.cursor(), Some(2));
    // A store-scoped reconciliation invalidates every run in that connection,
    // while the same signal from another connection is irrelevant (HS2-R6FZ54).
    feed.invalidate_store("another-source");
    assert!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .synced
            .is_empty()
    );
    feed.invalidate_store(&m.target_connection());
    assert_eq!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .synced,
        [run_one.clone(), run_two.clone()]
    );
    // The first run's ticket completes on the target: only that run is synced, and
    // it completes without anyone asking for a sync.
    complete(&m, &first);
    feed.push(&m.target_connection(), &first);
    let changed = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(changed.synced, std::slice::from_ref(&run_one));
    assert_eq!(
        m.runtime.run(&m.owner.id, &run_one).unwrap().state,
        RunState::Completed
    );
    assert_eq!(
        m.runtime.run(&m.owner.id, &run_two).unwrap().state,
        RunState::Dispatched
    );
    // The same change delivered again (a replay) is harmless and adds no event.
    let before = kinds(&m, &run_two).len();
    feed.push(&m.target_connection(), &second);
    feed.push(&m.target_connection(), &second);
    let replayed = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(replayed.synced, std::slice::from_ref(&run_two));
    assert_eq!(kinds(&m, &run_two).len(), before);
    // The stream of the completed run: dispatched, observed, then completed from the
    // target, each once.
    use RunEventKind::{Observed, State};
    use RunEventSource::{Orchestrator, Target};
    assert_eq!(
        kinds(&m, &run_one),
        [
            (
                State,
                Orchestrator,
                Some(RunState::Dispatched),
                Some("claimed".into())
            ),
            (Observed, Target, None, Some("started".into())),
            // HS2-WBREDM: connecting reconciles the run once; its outcome is one event.
            (
                RunEventKind::Reconciled,
                Orchestrator,
                None,
                Some("continue".into())
            ),
            (
                State,
                Target,
                Some(RunState::Completed),
                Some("target_completed".into())
            ),
            (Observed, Target, None, Some("completed".into())),
        ]
    );
    // The host lost its backlog: every remaining run is caught up.
    feed.overflow.store(true, Ordering::SeqCst);
    let overflow = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(overflow.synced, std::slice::from_ref(&run_two));
    feed.overflow.store(false, Ordering::SeqCst);
    // The last run ends: the watch goes idle again and stops asking.
    complete(&m, &second);
    feed.push(&m.target_connection(), &second);
    m.runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    let calls = feed.calls().len();
    let idle = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(idle, WatchStep::default());
    assert_eq!(feed.calls().len(), calls);
    assert_eq!(state.cursor(), None);
}

#[test]
fn hs2_7qhwhj_an_outage_marks_runs_stale_once_and_reconnect_replays_from_the_cursor() {
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let orchestration = m.orchestration_ticket("Coordinate");
    let ticket = target_ticket(&m, "Watched");
    let run_id = dispatch(&m, &orchestration, &ticket, "op-1", "worker-a");
    let mut state = WatchState::default();
    // Never observed yet: the status says so rather than implying it is current.
    let unknown = m.runtime.run_status(&m.owner.id, &run_id).unwrap();
    assert_eq!(unknown.reachability, "unknown");
    assert!(unknown.stale);
    assert_eq!(unknown.last_confirmed_at_ms, None);
    m.runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    let confirmed = m.runtime.run_status(&m.owner.id, &run_id).unwrap();
    assert_eq!(confirmed.reachability, "reachable");
    assert!(!confirmed.stale);
    assert_eq!(confirmed.run.observed.as_ref().unwrap().status, "started");
    assert_eq!(
        confirmed
            .run
            .observed
            .as_ref()
            .unwrap()
            .claimed_by
            .as_deref(),
        Some("worker-a")
    );
    // The change stream fails but the target still answers reads: the watch backs off
    // and the run stays confirmed.
    feed.failing.store(true, Ordering::SeqCst);
    let flaky = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(flaky.active && flaky.failed);
    assert_eq!(flaky.synced, std::slice::from_ref(&run_id));
    assert_eq!(state.cursor(), Some(0));
    assert_eq!(
        m.runtime
            .run_status(&m.owner.id, &run_id)
            .unwrap()
            .reachability,
        "reachable"
    );
    // The target itself becomes unusable (its source is disabled): the run goes stale
    // and keeps its last confirmed state. The outage is one event, however long it lasts.
    let disabled = |disabled: bool| {
        // A git source cannot be disabled; unbinding is how this fixture loses the target.
        let _ = disabled;
    };
    disabled(true);
    let binding = m.runtime.resolve(&m.reference(1), &mut tx).unwrap().binding;
    let destination = binding.destination.clone();
    m.runtime
        .request(
            "DELETE",
            &format!(
                "/checkouts/{}/orchestration/targets/{}/binding",
                m.owner.id,
                id(1)
            ),
            &json!({"target":m.reference(1),"expected_binding_revision":binding.revision,
                "previous_destination":destination}),
            &mut tx,
        )
        .unwrap();
    // While the target was unreachable its ticket changed.
    feed.failing.store(false, Ordering::SeqCst);
    complete(&m, &ticket);
    feed.push(&m.target_connection(), &ticket);
    for _ in 0..3 {
        let down = m
            .runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
        assert!(down.active && down.failed);
        assert!(down.synced.is_empty());
    }
    let stale = m.runtime.run_status(&m.owner.id, &run_id).unwrap();
    assert_eq!(stale.reachability, "unreachable");
    assert!(stale.stale);
    assert_eq!(stale.run.state, RunState::Dispatched);
    assert_eq!(stale.run.observed.as_ref().unwrap().status, "started");
    assert_eq!(
        stale.run.unreachable.as_ref().unwrap().reason,
        "target_unavailable"
    );
    let outages = kinds(&m, &run_id)
        .into_iter()
        .filter(|event| event.0 == RunEventKind::TargetUnreachable)
        .count();
    assert_eq!(outages, 1);
    // The cursor was kept through the outage.
    assert_eq!(state.cursor(), Some(0));
    assert!(matches!(
        m.runtime
            .run_sync(&m.owner.id, &run_id, Some(&worker()), &mut tx),
        Err(OrchestrationError::Denied(DenialReason::TargetUnavailable))
    ));
    // Bound again: the next step replays the change that happened meanwhile.
    m.runtime
        .bind(
            BindTarget {
                target: m.reference(1),
                expected_manifest_revision: m
                    .runtime
                    .declarations(&m.owner.id)
                    .unwrap()
                    .revision
                    .unwrap(),
                expected_binding_revision: binding.revision + 1,
                previous_destination: None,
                destination: destination.unwrap(),
            },
            &mut tx,
        )
        .unwrap();
    let back = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(!back.failed);
    assert_eq!(back.synced, std::slice::from_ref(&run_id));
    assert_eq!(feed.calls().last().unwrap().0, Some(0));
    let done = m.runtime.run_status(&m.owner.id, &run_id).unwrap();
    assert_eq!(done.run.state, RunState::Completed);
    assert_eq!(done.reachability, "reachable");
    let stream: Vec<_> = kinds(&m, &run_id).into_iter().map(|e| e.0).collect();
    use RunEventKind::{Observed, Reconciled, State, TargetReachable, TargetUnreachable};
    // HS2-WBREDM: each new reconciliation outcome is one event: confirmed on connect,
    // held while the target could not be verified. The finished run keeps none.
    assert_eq!(
        stream,
        [
            State,
            Observed,
            Reconciled,
            TargetUnreachable,
            Reconciled,
            State,
            Observed,
            TargetReachable
        ]
    );
}

#[test]
fn hs2_7qhwhj_events_replay_by_cursor_and_wait_for_the_next_one_without_polling() {
    let m = machine(10, false, unsupported);
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let orchestration = m.orchestration_ticket("Coordinate");
    let ticket = target_ticket(&m, "Watched");
    let events = format!("/checkouts/{}/orchestration/run-events", m.owner.id);
    // Nothing yet: an immediate read is empty and creates nothing.
    assert_eq!(
        m.runtime
            .request("GET", &events, &Value::Null, &mut tx)
            .unwrap(),
        json!({"entries":[],"cursor":0,"gap":false,"more":false})
    );
    // A waiting read ends at its deadline with the same cursor.
    let started = std::time::Instant::now();
    let empty = m.runtime.run_events(&m.owner.id, 0, 10, None, 300).unwrap();
    assert!(empty.entries.is_empty());
    assert_eq!(empty.cursor, 0);
    assert!(started.elapsed() >= std::time::Duration::from_millis(250));
    // A waiting read returns as soon as an event is recorded, long before its deadline.
    let run_id = std::thread::scope(|scope| {
        let waiter = scope.spawn(|| {
            let started = std::time::Instant::now();
            let page = m
                .runtime
                .run_events(&m.owner.id, 0, 10, None, 15_000)
                .unwrap();
            (page, started.elapsed())
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        let run_id = dispatch(&m, &orchestration, &ticket, "op-1", "worker-a");
        let (page, waited) = waiter.join().unwrap();
        assert!(!page.entries.is_empty());
        assert_eq!(
            page.entries[0].record.run_id.as_deref(),
            Some(run_id.as_str())
        );
        assert!(waited < std::time::Duration::from_secs(10), "{waited:?}");
        run_id
    });
    // Cursor replay through the route, filtered to one run.
    m.runtime
        .run_renew(&m.owner.id, &run_id, Some(60), Some(&worker()), &mut tx)
        .unwrap();
    m.runtime
        .run_cancel(&m.owner.id, &run_id, Some(&worker()), &mut tx)
        .unwrap();
    let first = m
        .runtime
        .request(
            "GET",
            &format!("{events}?after=0&limit=1&run={run_id}"),
            &Value::Null,
            &mut tx,
        )
        .unwrap();
    assert_eq!(first["entries"].as_array().unwrap().len(), 1);
    assert_eq!(first["entries"][0]["kind"], "state");
    assert_eq!(first["entries"][0]["state"], "dispatched");
    assert_eq!(first["entries"][0]["source"], "orchestrator");
    assert_eq!(first["more"], true);
    let rest = m
        .runtime
        .request(
            "GET",
            &format!("{events}?after={}&run={run_id}", first["cursor"]),
            &Value::Null,
            &mut tx,
        )
        .unwrap();
    let rest_kinds: Vec<_> = rest["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(rest_kinds, ["lease", "state"]);
    assert_eq!(rest["entries"][1]["state"], "cancelled");
    // The status route answers from the record alone.
    let status = m
        .runtime
        .request(
            "GET",
            &format!(
                "/checkouts/{}/orchestration/runs/{run_id}/status",
                m.owner.id
            ),
            &Value::Null,
            &mut tx,
        )
        .unwrap();
    assert_eq!(status["state"], "cancelled");
    assert_eq!(status["reachability"], "unknown");
    assert_eq!(status["stale"], true);
    for bad in ["?after=x", "?run=nope", "?wait_ms=-1"] {
        assert!(
            m.runtime
                .request("GET", &format!("{events}{bad}"), &Value::Null, &mut tx)
                .is_err(),
            "{bad}"
        );
    }
    assert!(is_path(&events));
    assert!(is_machine_path(&events));
    // A host without a change stream says so; the hosted route is not machine-fenced.
    let hosted = format!("/checkouts/{}/target-events", m.target.id);
    assert!(is_path(&hosted));
    assert!(!is_machine_path(&hosted));
    assert_eq!(
        op(m.runtime.request("GET", &hosted, &Value::Null, &mut tx)),
        TargetOpError::PeerUnsupported
    );
    let _ = human();
}

/// Replaces the synthetic peer's milestone response while enabled.
struct MilestoneResponse {
    peer: Arc<RemotePeer>,
    replacement: Vec<u8>,
    enabled: AtomicBool,
}

impl RemoteTransport for MilestoneResponse {
    fn probe(
        &self,
        origin: &str,
        creds: &RemoteCredentials,
    ) -> Result<RemoteSnapshot, RemoteFailure> {
        self.peer.probe(origin, creds)
    }
}

impl RemoteCheckoutTransport for MilestoneResponse {
    fn checkout_projection(
        &self,
        origin: &str,
        creds: &RemoteCredentials,
        checkout_id: &str,
    ) -> Result<CheckoutProjection, TargetFailure> {
        self.peer.checkout_projection(origin, creds, checkout_id)
    }

    fn target_call(
        &self,
        origin: &str,
        creds: &RemoteCredentials,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<TargetReply, TargetFailure> {
        let mut reply = self.peer.target_call(origin, creds, method, path, body)?;
        if reply.status == 200
            && path.contains("/target-milestones?")
            && self.enabled.load(Ordering::SeqCst)
        {
            reply.body.clone_from(&self.replacement);
        }
        Ok(reply)
    }
}

#[test]
fn hs2_7qhwhj_a_remote_target_is_followed_through_the_reviewed_transport() {
    let feed = Arc::new(Feed::default());
    let peer = Arc::new(RemotePeer {
        hosted: machine_with(99, false, unsupported, Some(feed.clone())),
        calls: Mutex::new(Vec::new()),
        status_override: Mutex::new(None),
        offline: Default::default(),
    });
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let project = root.path().join("owner");
    std::fs::create_dir(&project).unwrap();
    let store_path = root.path().join("owner-store");
    let owner_store = hotsheet_ticketing::FsStore::init_git(
        &store_path,
        &hotsheet_ticketing::StoreMetadata::new("OWN"),
    )
    .unwrap();
    let checkouts = CheckoutRegistry::new(home.join("checkouts.json"));
    let owner = checkouts
        .register(&project, None, None, vec![store_path])
        .unwrap();
    let secrets = Arc::new(Memory::default());
    let mut runtime = OrchestrationRuntime::new(
        home,
        checkouts,
        ProviderConfigRegistry::new(root.path().join("providers.json")),
        secrets.clone(),
        peer.clone(),
        id(10),
    )
    .unwrap();
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let target = TargetRef {
        owner_checkout_id: owner.id.clone(),
        target_id: id(1),
    };
    let manifest = runtime
        .replace(
            &owner.id,
            ReplaceTargets {
                expected_revision: None,
                targets: vec![TargetDeclaration {
                    target_id: id(1),
                    state: DeclarationState::Active,
                    label: "Remote".into(),
                    expected_repository_identity: None,
                    site_of: None,
                }],
            },
            &mut tx,
        )
        .unwrap();
    let registered = runtime
        .remotes
        .register(
            RegisterRemote {
                id: id(20),
                label: "Synthetic peer".into(),
                origin: "http://127.0.0.1:8765".into(),
                expected_server_id: id(99),
                credentials: credentials(),
            },
            secrets.as_ref(),
            peer.as_ref(),
            100,
        )
        .unwrap();
    let projection = peer
        .hosted
        .runtime
        .checkout_projection(&peer.hosted.target.id)
        .unwrap();
    runtime
        .bind(
            BindTarget {
                target: target.clone(),
                expected_manifest_revision: manifest.revision.unwrap(),
                expected_binding_revision: 0,
                previous_destination: None,
                destination: TargetDestination::Remote {
                    registration_id: id(20),
                    identity: registered.remote.identity,
                    checkout_id: projection.checkout_id,
                    checkout_authority: projection.checkout_authority,
                },
            },
            &mut tx,
        )
        .unwrap();
    allow_on(
        &runtime,
        &target.owner_checkout_id,
        &target.target_id,
        &[TargetAction::WorkStart],
        &[],
        &mut tx,
    );
    let orchestration = ops::create(
        &owner_store,
        ulid::Ulid::new(),
        "OWN",
        NOW.into(),
        NewTicket {
            title: "Coordinate remotely".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let ticket = target_ticket(&peer.hosted, "Remote work");
    let connection = peer.hosted.target_connection();
    let run_id = runtime
        .run_dispatch(
            &owner.id,
            serde_json::from_value(json!({
                "ticket": {"native_id": orchestration.slug},
                "target_id": id(1), "connection_id": connection,
                "native_id": ticket.id.to_string(), "operation_id": "op-1",
                "worker_id": "remote-worker",
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap()
        .run
        .run_id;
    let mut state = WatchState::default();
    runtime.watch_step(&owner.id, &id(1), &mut state, 8_000, &mut tx);
    // The peer's ticket is claimed by someone else there; the feed says it changed.
    ops::release(
        &peer.hosted.target_store,
        &ticket.id,
        NOW.into(),
        "remote-worker",
        false,
    )
    .unwrap();
    ops::claim_with_eta(
        &peer.hosted.target_store,
        &ticket.id,
        &NOW.into(),
        LEASE.into(),
        "peer-human",
        None,
        None,
    )
    .unwrap();
    feed.push(&connection, &ticket);
    let step = runtime.watch_step(&owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(step.synced, std::slice::from_ref(&run_id));
    let status = runtime.run_status(&owner.id, &run_id).unwrap();
    assert_eq!(status.run.state, RunState::Intervened);
    assert_eq!(
        status.run.observed.as_ref().unwrap().claimed_by.as_deref(),
        Some("peer-human")
    );
    // The watch reached the peer's hosted feed with its cursor, through the transport.
    let paths: Vec<_> = peer
        .calls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|call| call.1.contains("/target-events"))
        .map(|call| call.1.clone())
        .collect();
    assert_eq!(
        paths,
        [
            format!("/checkouts/{}/target-events", peer.hosted.target.id),
            format!(
                "/checkouts/{}/target-events?since=0&wait_ms=8000",
                peer.hosted.target.id
            ),
        ]
    );
    // The peer goes away: the run is stale with its last confirmed state intact.
    *peer
        .status_override
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(503);
    let down = runtime.watch_step(&owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(down.failed);
    let stale = runtime.run_status(&owner.id, &run_id).unwrap();
    assert_eq!(stale.reachability, "unreachable");
    assert_eq!(
        stale.run.observed.as_ref().unwrap().claimed_by.as_deref(),
        Some("peer-human")
    );
    assert_eq!(state.cursor(), Some(1));

    // HS2-2CR7H3: an invalid reply invalidates a prior milestone observation on the
    // follower path. An ordinary failure to contact the peer keeps the last read.
    *peer.status_override.lock().unwrap() = None;
    let registry = hotsheet_ticketing::milestones::MilestoneRegistry::for_checkout(Path::new(
        &peer.hosted.target.root,
    ));
    let milestone = registry.create("Synthetic release", None, None).unwrap();
    let member = target_ticket(&peer.hosted, "Completed milestone member");
    ops::update(
        &peer.hosted.target_store,
        &member.id,
        NOW.into(),
        TicketPatch {
            milestone: Some(Some(milestone.id.clone())),
            status: Some(Status::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    let next = target_ticket(&peer.hosted, "After the milestone");
    let defined = runtime
        .readiness_define(
            &owner.id,
            serde_json::from_value(json!({
                "ticket": {"native_id": orchestration.slug},
                "target_id": id(1), "connection_id": connection, "native_id": next.id.to_string(),
                "prerequisites": [{"kind":"milestone", "target_id":id(1),
                    "milestone_id":milestone.title, "gates":"none"}],
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let step_id = &defined.readiness.step.step_id;
    assert_eq!(defined.readiness.level.code(), "confirmed");
    assert_eq!(
        defined.readiness.step.prerequisites[0].milestone_key(),
        Some((id(1), milestone.id.clone()))
    );
    for (status, expected_level) in [
        (Some(503), "confirmed"),
        (Some(200), "stale"), // HTTP success with the fixture's malformed body.
        (None, "confirmed"),
    ] {
        *peer.status_override.lock().unwrap() = status;
        runtime
            .refresh_milestones(
                &owner.id,
                vec![(id(1), milestone.id.clone())],
                Some(&worker()),
                false,
                &mut tx,
            )
            .unwrap();
        let current = runtime.readiness(&owner.id, step_id, &mut tx).unwrap();
        assert_eq!(current.readiness.level.code(), expected_level);
    }

    // HS2-2P66T9: a full roster of finished members can only speak for its own ID.
    let other = registry.create("Another release", None, None).unwrap();
    let mut replacement = peer
        .hosted
        .runtime
        .hosted_milestone(&peer.hosted.target.id, &milestone.id)
        .unwrap();
    replacement.milestone_id = other.id;
    replacement.title = Some(other.title);
    let transport = Arc::new(MilestoneResponse {
        peer,
        replacement: serde_json::to_vec(&replacement).unwrap(),
        enabled: AtomicBool::new(true),
    });
    runtime.transport = transport.clone();
    let saved = || {
        runtime
            .plan()
            .milestones(&owner.id)
            .unwrap()
            .into_iter()
            .find(|record| record.milestone_id == milestone.id)
            .unwrap()
            .facts
    };
    let exact = saved().observed;
    let assert_stale = || {
        let facts = saved();
        assert_eq!(facts.observed, exact);
        assert_eq!(
            facts
                .unreachable
                .as_ref()
                .map(|value| value.reason.as_str()),
            Some(TargetFailure::InvalidResponse.code())
        );
    };

    let explicit = runtime
        .readiness_refresh(
            &owner.id,
            &RefreshReadiness {
                step_id: Some(step_id.clone()),
            },
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let [unverified] = explicit.unverified_milestones.as_slice() else {
        panic!("expected exactly one unverified milestone");
    };
    assert_eq!(unverified.target_id, id(1));
    assert_eq!(unverified.milestone_id, milestone.id);
    assert_eq!(explicit.plan.steps[0].readiness.level.code(), "stale");
    assert_stale();

    let mut state = WatchState::default();
    for (mismatched, expected_level) in
        [(false, "confirmed"), (true, "stale"), (false, "confirmed")]
    {
        transport.enabled.store(mismatched, Ordering::SeqCst);
        feed.milestones_changed();
        let followed = runtime.watch_step(&owner.id, &id(1), &mut state, 8_000, &mut tx);
        assert!(!followed.failed);
        let current = runtime.readiness(&owner.id, step_id, &mut tx).unwrap();
        assert_eq!(current.readiness.level.code(), expected_level);
        if mismatched {
            assert_stale();
        } else {
            assert!(saved().unreachable.is_none());
            assert_eq!(saved().observed, exact);
        }
    }
}

#[test]
fn hs2_wbredm_the_follower_reconciles_every_run_on_connect_and_on_reconnect() {
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let orchestration = m.orchestration_ticket("Coordinate");
    let first = target_ticket(&m, "First");
    let second = target_ticket(&m, "Second");
    let run_one = dispatch(&m, &orchestration, &first, "op-1", "worker-a");
    let run_two = dispatch(&m, &orchestration, &second, "op-22", "worker-b");
    let outcome = |run_id: &str| {
        m.runtime
            .run(&m.owner.id, run_id)
            .unwrap()
            .reconciliation
            .map(|found| found.disposition.code())
    };
    assert_eq!(outcome(&run_one), None);
    // A restarted host starts a follower, and its first step reconciles every run.
    let mut state = WatchState::default();
    let connected = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(connected.synced, [run_one.clone(), run_two.clone()]);
    assert_eq!(outcome(&run_one), Some("continue"));
    assert_eq!(outcome(&run_two), Some("continue"));
    // A quiet step reconciles nothing and reports nothing.
    let before = kinds(&m, &run_two).len();
    let quiet = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(quiet.synced.is_empty() && !quiet.failed);
    assert_eq!(kinds(&m, &run_two).len(), before);
    // The change stream drops, and while it is down a claim is released without the
    // feed ever naming that ticket.
    feed.failing.store(true, Ordering::SeqCst);
    let down = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(down.failed);
    ops::release(&m.target_store, &second.id, NOW.into(), "worker-b", false).unwrap();
    feed.failing.store(false, Ordering::SeqCst);
    // Reconnecting reconciles every run, not only the tickets the feed replays.
    let back = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(!back.failed);
    assert_eq!(back.synced, [run_one.clone(), run_two.clone()]);
    let taken = m.runtime.run(&m.owner.id, &run_two).unwrap();
    assert_eq!(taken.state, RunState::Intervened);
    assert_eq!(outcome(&run_two), Some("needs_attention"));
    assert_eq!(outcome(&run_one), Some("continue"));
    // Reconnecting is one reconciliation: the following quiet step does nothing.
    let before = kinds(&m, &run_two).len();
    let quiet = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(quiet.synced.is_empty());
    assert_eq!(kinds(&m, &run_two).len(), before);
    assert_eq!(
        kinds(&m, &run_two)
            .into_iter()
            .filter(|event| event.0 == RunEventKind::Reconciled)
            .map(|event| event.3.unwrap())
            .collect::<Vec<_>>(),
        ["continue", "needs_attention"]
    );
}

/// HS2-257Q2Z: record a running session of the owner on target 1, hosted as
/// `hosted_id`, started by `worker-1`, optionally for a run.
fn hosted_session(
    m: &Machine,
    hosted_id: &str,
    run_id: Option<String>,
    tx: &mut Transaction<'_>,
) -> String {
    use hotsheet_ticketing::orchestration::{
        HostedRef, NewSession, SessionRegistry, SessionRole, SessionState, SessionUpdate,
    };
    let registry = SessionRegistry::new(&m.home);
    let (session, _) = registry
        .begin(
            &m.owner.id,
            NewSession {
                operation_id: format!("op-{}", &hosted_id[20..]),
                target_id: id(1),
                role: SessionRole::Worker,
                tool: "claude".into(),
                model: None,
                effort: None,
                account: None,
                run_id,
                replaces: None,
            },
            Some("worker-1".into()),
            tx,
        )
        .unwrap();
    registry
        .update(
            &m.owner.id,
            &session.session_id,
            SessionUpdate {
                to: Some(SessionState::Running),
                hosted: Some(HostedRef {
                    server_id: id(900),
                    session_id: hosted_id.into(),
                    worker_id: "worker-hosted".into(),
                }),
                ..SessionUpdate::default()
            },
            tx,
        )
        .unwrap();
    session.session_id
}

#[test]
fn hs2_257q2z_a_target_with_only_a_session_is_followed_and_its_changes_wake_the_scheduler() {
    use hotsheet_ticketing::orchestration::{SessionRegistry, SessionState, SessionUpdate};
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let mut state = WatchState::default();
    // Neither a run nor a session: nothing is asked.
    assert_eq!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx),
        WatchStep::default()
    );
    assert!(feed.calls().is_empty());
    let session = hosted_session(&m, &id(901), None, &mut tx);
    // A session alone is followed. The handshake cannot tell what happened before,
    // so the scheduler is woken once.
    let first = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(
        first.active && !first.failed && first.woke_scheduler,
        "{first:?}"
    );
    assert!(first.synced.is_empty());
    assert_eq!(feed.calls(), [(None, 0)]);
    // Quiet: nothing to wake for.
    let quiet = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(quiet.active && !quiet.woke_scheduler);
    // Another orchestrator's (or a person's) session on the host is not news here.
    feed.session(&id(902));
    let other = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(!other.woke_scheduler);
    // The owner's session finished a turn on its host: wake. Repeated and replayed
    // changes wake each time they arrive and never sync anything.
    for _ in 0..2 {
        feed.session(&id(901));
        feed.session(&id(901));
        let turn = m
            .runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
        assert!(turn.woke_scheduler && turn.synced.is_empty());
    }
    // A ticket changed (a claim taken or let go) while the session works no run.
    let ticket = target_ticket(&m, "Claimed by the session");
    feed.push(&m.target_connection(), &ticket);
    let claimed = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(claimed.woke_scheduler);
    // The session ends: the follower goes idle and stops asking.
    SessionRegistry::new(&m.home)
        .update(
            &m.owner.id,
            &session,
            SessionUpdate {
                to: Some(SessionState::Lost),
                ..SessionUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    let calls = feed.calls().len();
    assert_eq!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx),
        WatchStep::default()
    );
    assert_eq!(feed.calls().len(), calls);
    // Empty, then refilled: a new session is followed from a new handshake.
    hosted_session(&m, &id(903), None, &mut tx);
    let refilled = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(refilled.active && refilled.woke_scheduler);
    assert_eq!(feed.calls().last(), Some(&(None, 0)));
}

#[test]
fn hs2_257q2z_a_session_working_an_unfinished_run_learns_ticket_changes_from_the_run() {
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let orchestration = m.orchestration_ticket("Coordinate");
    let ticket = target_ticket(&m, "Worked by the session");
    let run_id = dispatch(&m, &orchestration, &ticket, "op-1", "worker-a");
    hosted_session(&m, &id(901), Some(run_id.clone()), &mut tx);
    let mut state = WatchState::default();
    m.runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    // The run's ticket changed: the run is synced (its event wakes the loop), and the
    // follower does not wake it a second time.
    feed.push(&m.target_connection(), &ticket);
    let synced = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(synced.synced, std::slice::from_ref(&run_id));
    assert!(!synced.woke_scheduler);
    // HS2-XHQ1EH: reading sessions is consented to, so a run's sync also reads the
    // run's sessions from their host. No host here knows a scripted session, so it
    // reads as lost; each later step follows a fresh one.
    hosted_session(&m, &id(902), Some(run_id.clone()), &mut tx);
    // Its turn end has no run event, so it still wakes the loop.
    feed.session(&id(902));
    let turn = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(turn.woke_scheduler && turn.synced.is_empty(), "{turn:?}");
    // The run finishes: the session works no unfinished run, so a ticket change wakes.
    complete(&m, &ticket);
    feed.push(&m.target_connection(), &ticket);
    let finished = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(finished.synced, std::slice::from_ref(&run_id));
    assert_eq!(
        m.runtime.run(&m.owner.id, &run_id).unwrap().state,
        RunState::Completed
    );
    hosted_session(&m, &id(903), None, &mut tx);
    let other = target_ticket(&m, "Next");
    feed.push(&m.target_connection(), &other);
    let free = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(free.active && free.woke_scheduler && free.synced.is_empty());
}

#[test]
fn hs2_257q2z_a_page_without_sessions_reads_as_before() {
    let page: TargetEventPage =
        serde_json::from_value(json!({"cursor":3,"events":[],"overflow":false})).unwrap();
    assert!(page.sessions.is_empty());
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        json!({"cursor":3,"events":[],"overflow":false})
    );
    let with: TargetEventPage = serde_json::from_value(
        json!({"cursor":4,"events":[],"sessions":[{"cursor":4,"session_id":"t"}],"overflow":false}),
    )
    .unwrap();
    assert_eq!(with.sessions[0].session_id, "t");
}

/// HS2-TMA4YA: a prerequisite ticket no run stands on is followed on the target's
/// change feed, and its completion publishes the waiting step's new level.
#[test]
fn hs2_tma4ya_a_planned_ticket_without_a_run_is_followed_and_publishes_its_level() {
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let mut state = WatchState::default();
    let orchestration = m.orchestration_ticket("Coordinate");
    let before = target_ticket(&m, "Must finish first");
    let after = target_ticket(&m, "Then this");
    let unrelated = target_ticket(&m, "Not planned");
    // Nothing planned and no run: idle, nothing asked.
    assert_eq!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx),
        WatchStep::default()
    );
    assert!(feed.calls().is_empty());
    let step_id = m
        .runtime
        .readiness_define(
            &m.owner.id,
            serde_json::from_value(json!({
                "ticket": {"connection_id": m.owner_connection(),
                    "native_id": orchestration.id.to_string()},
                "target_id": id(1), "connection_id": m.target_connection(),
                "native_id": after.slug,
                "prerequisites": [{"kind": "ticket", "target_id": id(1),
                    "connection_id": m.target_connection(), "native_id": before.slug,
                    "gates": "none"}],
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap()
        .readiness
        .step
        .step_id;
    assert_eq!(m.runtime.planned_targets(&m.owner.id), [id(1)]);
    let levels = |m: &Machine| -> Vec<String> {
        m.runtime
            .run_events(&m.owner.id, 0, 500, Some(&step_id), 0)
            .unwrap()
            .entries
            .into_iter()
            .filter_map(|entry| entry.record.reason)
            .collect()
    };
    assert_eq!(levels(&m).last().map(String::as_str), Some("blocked"));
    // First contact: a handshake, and both planned tickets are read once.
    let first = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(first.active && !first.failed);
    assert_eq!(first.refreshed, 2);
    assert!(first.synced.is_empty());
    // Quiet, or a change to a ticket the plan does not name: nothing is read.
    let quiet = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(quiet.refreshed, 0);
    feed.push(&m.target_connection(), &unrelated);
    assert_eq!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .refreshed,
        0
    );
    feed.invalidate_store("another-source");
    assert_eq!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .refreshed,
        0
    );
    feed.invalidate_store(&m.target_connection());
    assert_eq!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .refreshed,
        2
    );
    // The prerequisite completes on the target with no run on it: the change is read
    // and the step's new level is published, with nobody asking for a refresh.
    complete(&m, &before);
    feed.push(&m.target_connection(), &before);
    let changed = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(changed.refreshed, 1);
    assert_eq!(levels(&m).last().map(String::as_str), Some("confirmed"));
    // The same change again publishes nothing new.
    let count = levels(&m).len();
    feed.push(&m.target_connection(), &before);
    m.runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(levels(&m).len(), count);
    // An overflow means the follower cannot tell what it missed: every planned
    // ticket is read again.
    feed.overflow.store(true, Ordering::SeqCst);
    assert_eq!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .refreshed,
        2
    );
    feed.overflow.store(false, Ordering::SeqCst);
    // Once the step is removed nothing is followed and nothing is asked.
    m.runtime
        .readiness_remove(
            &m.owner.id,
            &PlanStepRef {
                step_id: step_id.clone(),
                plan_update: None,
            },
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    assert!(m.runtime.planned_targets(&m.owner.id).is_empty());
    let asked = feed.calls().len();
    assert!(
        !m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .active
    );
    assert_eq!(feed.calls().len(), asked);
}

/// HS2-TMA4YA: the follower's read is opportunistic. A planned ticket it cannot read
/// (here the target is unbound) does not make the step stale; an explicit refresh would.
#[test]
fn hs2_tma4ya_a_follower_read_that_fails_changes_no_level() {
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let orchestration = m.orchestration_ticket("Coordinate");
    let before = target_ticket(&m, "First");
    let after = target_ticket(&m, "Then");
    let step_id = m
        .runtime
        .readiness_define(
            &m.owner.id,
            serde_json::from_value(json!({
                "ticket": {"connection_id": m.owner_connection(),
                    "native_id": orchestration.id.to_string()},
                "target_id": id(1), "connection_id": m.target_connection(),
                "native_id": after.slug,
                "prerequisites": [{"kind": "ticket", "target_id": id(1),
                    "connection_id": m.target_connection(), "native_id": before.slug,
                    "gates": "none"}],
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap()
        .readiness
        .step
        .step_id;
    let mut state = WatchState::default();
    m.runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    let published = |m: &Machine| {
        m.runtime
            .run_events(&m.owner.id, 0, 500, Some(&step_id), 0)
            .unwrap()
            .entries
            .len()
    };
    let count = published(&m);
    // The target becomes unreadable for the gate; a change arrives anyway.
    super::tickets::unbind(&m, 1, &mut tx);
    feed.push(&m.target_connection(), &before);
    let step = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(step.refreshed, 1);
    assert_eq!(
        published(&m),
        count,
        "no stale level from a failed follower read"
    );
}

/// HS2-RQDH0Q: once a run's site handoff is no longer asked about on a timer, a change
/// to its ticket (a note, a claim) wakes the scheduler, whose relay asks the home
/// again, although the run's sync has nothing new to report. Without that outcome the
/// same change wakes nothing beyond the run's own event.
#[test]
fn hs2_rqdh0q_a_ticket_change_wakes_a_run_whose_site_handoff_waits_on_a_person() {
    use hotsheet_ticketing::orchestration::{RunRegistry, RunUpdate};
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let orchestration = m.orchestration_ticket("Coordinate");
    let ticket = target_ticket(&m, "Worked on a site");
    let run_id = dispatch(&m, &orchestration, &ticket, "op-1", "worker-a");
    hosted_session(&m, &id(901), Some(run_id.clone()), &mut tx);
    let mut state = WatchState::default();
    m.runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    feed.push(&m.target_connection(), &ticket);
    let plain = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(!plain.woke_scheduler);
    // The timed asks gave up: the run's outcome names the home's waiting code.
    RunRegistry::new(&m.home)
        .update(
            &m.owner.id,
            &run_id,
            RunUpdate {
                reconciliation: Some(crate::orchestration::assignment::site_handoff_attention(
                    1_000,
                    "handoff_note_missing",
                )),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    // Repeated changes wake each time; a change to another ticket does not. No host
    // here knows a scripted session, so the run's sync above read it as lost; the
    // site's worker session is followed afresh (as above).
    hosted_session(&m, &id(910), Some(run_id.clone()), &mut tx);
    for _ in 0..2 {
        feed.push(&m.target_connection(), &ticket);
        let woken = m
            .runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
        assert!(woken.woke_scheduler, "{woken:?}");
    }
    let other = target_ticket(&m, "Unrelated");
    feed.push(&m.target_connection(), &other);
    let unrelated = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert!(!unrelated.woke_scheduler, "{unrelated:?}");
}

/// HS2-XA9DZA: a push from the site's checkout wakes the scheduler while a run there
/// was released by its worker or waits on a person for its site handoff, each time it
/// happens; a push while the run is still worked, or with no session there, does not.
#[test]
fn hs2_xa9dza_a_push_wakes_a_run_whose_site_handoff_is_pending() {
    use hotsheet_ticketing::orchestration::{RunRegistry, RunUpdate};
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let orchestration = m.orchestration_ticket("Coordinate");
    let ticket = target_ticket(&m, "Worked on a site");
    let run_id = dispatch(&m, &orchestration, &ticket, "op-1", "worker-a");
    let mut state = WatchState::default();
    let step = |state: &mut WatchState, tx: &mut Transaction<'_>| {
        m.runtime
            .watch_step(&m.owner.id, &id(1), state, 8_000, tx)
            .woke_scheduler
    };
    // No session of the owner there: a push tells the scheduler nothing.
    step(&mut state, &mut tx);
    feed.pushed();
    assert!(!step(&mut state, &mut tx));
    // A session works the run: its pushes while it works wake nothing.
    hosted_session(&m, &id(901), Some(run_id.clone()), &mut tx);
    feed.pushed();
    assert!(!step(&mut state, &mut tx));
    // The worker released its claim (the run was intervened): a push wakes, each time.
    let registry = RunRegistry::new(&m.home);
    registry
        .update(
            &m.owner.id,
            &run_id,
            RunUpdate {
                to: Some(RunState::Intervened),
                reason: Some("claim_released".into()),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    for _ in 0..2 {
        feed.pushed();
        assert!(step(&mut state, &mut tx));
    }
    // Nothing pushed since: nothing to wake for.
    assert!(!step(&mut state, &mut tx));
    // The timed asks gave up and the run waits on a person: a push wakes it too.
    registry
        .update(
            &m.owner.id,
            &run_id,
            RunUpdate {
                reconciliation: Some(crate::orchestration::assignment::site_handoff_attention(
                    1_000,
                    "handoff_fetch_failed",
                )),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    feed.pushed();
    assert!(step(&mut state, &mut tx));
}

/// HS2-BQN0M5: the automatic actions in the owner's audit.
fn auto_replans(m: &Machine) -> Vec<(AuditOutcome, Option<String>, Option<String>)> {
    m.runtime
        .audit(&m.owner.id, 0, 500)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.record.action == AUTO_REPLAN_ACTION)
        .map(|entry| {
            (
                entry.record.outcome,
                entry.record.reason,
                entry.record.actor_id,
            )
        })
        .collect()
}

fn set_status(m: &Machine, ticket: &Ticket, status: Status) {
    ops::update(
        &m.target_store,
        &ticket.id,
        NOW.into(),
        TicketPatch {
            status: Some(status),
            ..Default::default()
        },
    )
    .unwrap();
}

fn placement(m: &Machine, automatic: bool) {
    let mut rng = Rng(5_000 + u128::from(automatic));
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let current = m.runtime.policy(&m.owner.id).unwrap();
    m.runtime
        .set_policy(
            &m.owner.id,
            serde_json::from_value(json!({
                "expected_revision": current.revision,
                "policy": {
                    "tools": [{"tool": "claude", "max_sessions": 2}],
                    "targets": [{"target_id": id(1), "actions": ["tickets_read"],
                        "tools": [{"tool": "claude"}]}],
                    "placement": {"automatic": automatic},
                },
            }))
            .unwrap(),
            Some(&human()),
            &mut tx,
        )
        .unwrap();
}

/// HS2-BQN0M5: while the default goal is the only goal and orchestration runs, a ticket
/// a target reports that no step names starts one background Update Plan, from the
/// follower's change feed and never on a timer. Transitions: idle and paused start
/// nothing; a busy planner defers; a burst while an update drafts is one more update;
/// a planned ticket, a repeated change and an explicit goal start nothing; a reopened
/// ticket starts one; every automatic update is audited as `plan_update_auto`.
#[test]
fn hs2_bqn0m5_a_new_target_ticket_replans_the_default_goal_once() {
    use super::sessions::{Probe, ScriptedHost, roomy};
    use hotsheet_ticketing::orchestration::{AuditOutcome as O, PlanUpdateState};
    let feed = Arc::new(Feed::default());
    let mut m = machine_with(10, false, unsupported, Some(feed.clone()));
    let host = Arc::new(ScriptedHost::default());
    let probe = Arc::new(Probe::default());
    probe.set(|observation| *observation = roomy());
    m.runtime = m
        .runtime
        .clone()
        .with_capacity_probe(probe)
        .with_session_host(host.clone());
    let mut rng = Rng(9_100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let owner = m.owner.id.clone();
    let mut state = WatchState::default();
    let step = |state: &mut WatchState, tx: &mut Transaction<'_>| {
        m.runtime.watch_step(&owner, &id(1), state, 8_000, tx)
    };
    // Idle: nothing planned, no policy. No follower, no request.
    assert!(m.runtime.replan_targets(&owner).is_empty());
    assert_eq!(step(&mut state, &mut tx), WatchStep::default());
    assert!(feed.calls().is_empty());

    // Propose Plan opens the default goal; the plan names one target ticket.
    let planned = target_ticket(&m, "Already planned");
    let proposal = m
        .runtime
        .plan_propose(
            &owner,
            serde_json::from_value(json!({"tool": "claude", "model": "synthetic-model"})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let goal = proposal.goals[0].clone();
    assert!(goal.default_goal);
    let planner = proposal.session.session.session_id.clone();
    m.runtime
        .readiness_define(
            &owner,
            serde_json::from_value(json!({
                "ticket": {"connection_id": m.owner_connection(), "native_id": goal.native_id},
                "target_id": id(1), "connection_id": m.target_connection(),
                "native_id": planned.id.to_string(),
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    // Placement off: the planned ticket is followed, but nothing re-plans.
    placement(&m, false);
    assert!(m.runtime.replan_targets(&owner).is_empty());
    assert!(step(&mut state, &mut tx).active, "handshake");
    let early = target_ticket(&m, "Created while paused");
    feed.push(&m.target_connection(), &early);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert!(auto_replans(&m).is_empty());

    // Orchestration runs: every project target is followed for new tickets.
    placement(&m, true);
    assert_eq!(m.runtime.replan_targets(&owner), [id(1)]);
    // A quiet step asks for nothing.
    let launched = host.launches().len();
    let pushed = host.pushes().len();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    // A change to a planned ticket starts nothing.
    feed.push(&m.target_connection(), &planned);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);

    // A new ticket while the planner is still at work: deferred, nothing asked.
    host.set_busy(&planner, true);
    let first = target_ticket(&m, "New after the plan");
    feed.push(&m.target_connection(), &first);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Deferred);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Deferred);
    assert!(auto_replans(&m).is_empty());
    assert_eq!(host.pushes().len(), pushed);
    // The planner finishes its turn: the next follower step starts one update, in
    // that planner, acting as the orchestrator.
    host.set_busy(&planner, false);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    let started = m
        .runtime
        .plan_status(&owner, &mut tx)
        .unwrap()
        .update
        .unwrap();
    assert_eq!(started.state, PlanUpdateState::Drafting);
    assert_eq!(host.launches().len(), launched, "no second planner");
    assert_eq!(host.pushes().len(), pushed + 1);
    assert!(host.pushes().last().unwrap().1.contains("--plan-update"));
    let audited = auto_replans(&m);
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].0, O::Succeeded);
    assert_eq!(audited[0].1.as_deref(), Some("plan_update_started"));
    assert!(
        audited[0]
            .2
            .as_deref()
            .is_some_and(|actor| actor.starts_with("orchestrator")),
        "{audited:?}"
    );
    // Nothing more while quiet.
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);

    // A burst while that update drafts: deferred, then one more update.
    let burst: Vec<Ticket> = (0..3)
        .map(|n| target_ticket(&m, &format!("Burst {n}")))
        .collect();
    for ticket in &burst {
        feed.push(&m.target_connection(), ticket);
    }
    feed.push(&m.target_connection(), &burst[0]);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Deferred);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Deferred);
    assert_eq!(auto_replans(&m).len(), 1);
    m.runtime
        .plan_update_finish(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 2);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    m.runtime
        .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();

    // A ticket handed once starts nothing on its next change, while it stays open.
    feed.push(&m.target_connection(), &first);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    // Closed and reopened: one update again.
    set_status(&m, &first, Status::Completed);
    feed.push(&m.target_connection(), &first);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    set_status(&m, &first, Status::NotStarted);
    feed.push(&m.target_connection(), &first);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 3);
    m.runtime
        .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();

    // HS2-04WW8B: an overflow cannot say which tickets are new, so the target's open
    // tickets are listed; the one no step names and nobody saw starts one update.
    let unseen = target_ticket(&m, "Missed in an overflow");
    feed.push(&m.target_connection(), &unseen);
    feed.overflow.store(true, Ordering::SeqCst);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    feed.overflow.store(false, Ordering::SeqCst);
    assert_eq!(auto_replans(&m).len(), 4);
    m.runtime
        .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();

    // An explicit goal takes precedence: no re-plan, and no target followed for it.
    let explicit = m.orchestration_ticket("Ship the release");
    assert!(m.runtime.replan_targets(&owner).is_empty());
    let other = target_ticket(&m, "New under an explicit goal");
    feed.push(&m.target_connection(), &other);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    ops::update(
        &m.owner_store,
        &explicit.id,
        NOW.into(),
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    // Paused again: nothing either.
    placement(&m, false);
    let paused = target_ticket(&m, "New while paused");
    feed.push(&m.target_connection(), &paused);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert_eq!(auto_replans(&m).len(), 4);
}

/// HS2-BQN0M5: an update that started after a pending ticket was seen covered it, so
/// no second update follows; a target with no planned ticket is followed only while
/// the re-plan applies, and a person's own Update Plan is not audited as automatic.
#[test]
fn hs2_bqn0m5_an_update_started_after_the_ticket_covers_it() {
    use super::sessions::{Probe, ScriptedHost, roomy};
    let feed = Arc::new(Feed::default());
    let mut m = machine_with(10, false, unsupported, Some(feed.clone()));
    let host = Arc::new(ScriptedHost::default());
    let probe = Arc::new(Probe::default());
    probe.set(|observation| *observation = roomy());
    m.runtime = m
        .runtime
        .clone()
        .with_capacity_probe(probe)
        .with_session_host(host.clone());
    let mut rng = Rng(9_200);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let owner = m.owner.id.clone();
    let mut state = WatchState::default();
    let proposal = m
        .runtime
        .plan_propose(
            &owner,
            serde_json::from_value(json!({"tool": "claude"})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let planner = proposal.session.session.session_id.clone();
    placement(&m, true);
    // No step names a target ticket, yet the target is followed for new tickets.
    assert!(m.runtime.planned_targets(&owner).is_empty());
    assert_eq!(m.runtime.replan_targets(&owner), [id(1)]);
    assert!(
        m.runtime
            .watch_step(&owner, &id(1), &mut state, 8_000, &mut tx)
            .active
    );
    host.set_busy(&planner, true);
    let fresh = target_ticket(&m, "Seen before the press");
    feed.push(&m.target_connection(), &fresh);
    assert_eq!(
        m.runtime
            .watch_step(&owner, &id(1), &mut state, 8_000, &mut tx)
            .replan,
        AutoReplan::Deferred
    );
    // A person presses Update Plan once the planner is free: that planner sees the
    // ticket, so the follower asks for nothing more.
    host.set_busy(&planner, false);
    m.runtime
        .plan_update(
            &owner,
            serde_json::from_value(json!({"tool": "claude"})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(m.last_audit().0, "plan_update");
    m.runtime
        .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();
    assert_eq!(
        m.runtime
            .watch_step(&owner, &id(1), &mut state, 8_000, &mut tx)
            .replan,
        AutoReplan::Idle
    );
    assert!(auto_replans(&m).is_empty());
    // Paused with nothing planned: the follower ends and asks nothing more.
    placement(&m, false);
    let asked = feed.calls().len();
    assert!(
        !m.runtime
            .watch_step(&owner, &id(1), &mut state, 8_000, &mut tx)
            .active
    );
    assert_eq!(feed.calls().len(), asked);
}

/// HS2-G6F5BP: the re-plan memory survives a restart of the follower (a fresh
/// `WatchState`, as a server restart gives): a ticket pending when the server stopped
/// starts its update once at the first step after, even though that step is a
/// handshake; a ticket the planner left out stays left out; a memory file that does
/// not decode is replaced and the re-plan carries on; pausing forgets the memory.
#[test]
fn hs2_g6f5bp_the_replan_memory_survives_a_restart() {
    use super::sessions::{Probe, ScriptedHost, roomy};
    let feed = Arc::new(Feed::default());
    let mut m = machine_with(10, false, unsupported, Some(feed.clone()));
    let host = Arc::new(ScriptedHost::default());
    let probe = Arc::new(Probe::default());
    probe.set(|observation| *observation = roomy());
    m.runtime = m
        .runtime
        .clone()
        .with_capacity_probe(probe)
        .with_session_host(host.clone());
    let mut rng = Rng(9_300);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let owner = m.owner.id.clone();
    let memory_file = m
        .home
        .join(hotsheet_ticketing::orchestration::REPLAN_MEMORY_DIR)
        .join(format!("{owner}.json"));
    let remembered = || {
        hotsheet_ticketing::orchestration::ReplanMemoryStore::new(&m.home, &owner)
            .unwrap()
            .read()
            .unwrap()
    };
    let proposal = m
        .runtime
        .plan_propose(
            &owner,
            serde_json::from_value(json!({"tool": "claude"})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let planner = proposal.session.session.session_id.clone();
    placement(&m, true);
    let step = |state: &mut WatchState, tx: &mut Transaction<'_>| {
        m.runtime.watch_step(&owner, &id(1), state, 8_000, tx)
    };

    // A new ticket while the planner works: pending, and nothing asked yet. Only the
    // memory file says so.
    let mut before = WatchState::default();
    assert!(step(&mut before, &mut tx).active, "handshake");
    // HS2-04WW8B: the handshake only seeded the target's (empty) baseline.
    assert!(remembered().seeded(&id(1)));
    assert_eq!((remembered().pending(), remembered().handed()), (0, 0));
    host.set_busy(&planner, true);
    let pending = target_ticket(&m, "Pending at the restart");
    feed.push(&m.target_connection(), &pending);
    assert_eq!(step(&mut before, &mut tx).replan, AutoReplan::Deferred);
    assert_eq!((remembered().pending(), remembered().handed()), (1, 1));
    assert!(auto_replans(&m).is_empty());

    // The server restarts: a fresh follower whose first step is a handshake. The
    // planner is free by then, and the pending ticket starts its update once.
    drop(before);
    host.set_busy(&planner, false);
    let mut after = WatchState::default();
    assert_eq!(step(&mut after, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 1);
    assert_eq!(step(&mut after, &mut tx).replan, AutoReplan::Idle);
    assert_eq!((remembered().pending(), remembered().handed()), (0, 1));
    // The planner leaves it out.
    m.runtime
        .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();

    // Another restart, then the left-out ticket changes: nothing.
    drop(after);
    let mut again = WatchState::default();
    assert_eq!(step(&mut again, &mut tx).replan, AutoReplan::Idle);
    feed.push(&m.target_connection(), &pending);
    assert_eq!(step(&mut again, &mut tx).replan, AutoReplan::Idle);
    assert_eq!(auto_replans(&m).len(), 1);

    // A memory file that does not decode reads as empty and is replaced: a new ticket
    // still starts one update, and the file is readable again.
    std::fs::write(&memory_file, b"{ not a memory").unwrap();
    let fresh = target_ticket(&m, "New after a damaged memory");
    feed.push(&m.target_connection(), &fresh);
    assert_eq!(step(&mut again, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 2);
    assert_eq!(
        remembered().handed(),
        1,
        "replaced, holding only the new ticket"
    );
    m.runtime
        .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();

    // A missing file is an empty memory: the forgotten ticket counts as new once more.
    std::fs::remove_file(&memory_file).unwrap();
    feed.push(&m.target_connection(), &pending);
    assert_eq!(step(&mut again, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 3);
    m.runtime
        .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();

    // Paused: the re-plan no longer applies, and the memory is forgotten here and on
    // disk.
    assert!(memory_file.exists());
    placement(&m, false);
    step(&mut again, &mut tx);
    assert!(!memory_file.exists(), "forgotten on pause");
    assert_eq!(auto_replans(&m).len(), 3);
}

/// HS2-04WW8B: tickets created while no follower saw them are caught up. The first
/// step after the re-plan applies seeds the target's baseline and starts nothing;
/// after down-time (a fresh follower, as a restart gives) the handshake lists the
/// target's open tickets and one nobody saw starts exactly one update; repeated
/// handshakes start nothing new; a reconnect and an overflow catch up the same way; a
/// ticket a step names, or one closed meanwhile, starts nothing.
#[test]
fn hs2_04ww8b_tickets_created_while_unseen_are_caught_up() {
    use super::sessions::{Probe, ScriptedHost, roomy};
    let feed = Arc::new(Feed::default());
    let mut m = machine_with(10, false, unsupported, Some(feed.clone()));
    let host = Arc::new(ScriptedHost::default());
    let probe = Arc::new(Probe::default());
    probe.set(|observation| *observation = roomy());
    m.runtime = m
        .runtime
        .clone()
        .with_capacity_probe(probe)
        .with_session_host(host.clone());
    let mut rng = Rng(9_400);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let owner = m.owner.id.clone();
    let remembered = || {
        hotsheet_ticketing::orchestration::ReplanMemoryStore::new(&m.home, &owner)
            .unwrap()
            .read()
            .unwrap()
    };
    let step = |state: &mut WatchState, tx: &mut Transaction<'_>| {
        m.runtime.watch_step(&owner, &id(1), state, 8_000, tx)
    };
    let cancel = |tx: &mut Transaction<'_>| {
        m.runtime
            .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), tx)
            .unwrap();
    };
    // Open tickets before the re-plan applies.
    for n in 0..3 {
        target_ticket(&m, &format!("Existing {n}"));
    }
    let proposal = m
        .runtime
        .plan_propose(
            &owner,
            serde_json::from_value(json!({"tool": "claude"})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let planner = proposal.session.session.session_id.clone();
    let goal = proposal.goals[0].clone();
    placement(&m, true);

    // Seed: the handshake lists every open ticket and starts nothing.
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert!(remembered().seeded(&id(1)));
    assert_eq!(remembered().seen(), 3);
    assert_eq!((remembered().pending(), remembered().handed()), (0, 0));
    assert!(auto_replans(&m).is_empty());
    // A second handshake (a restart with nothing new) starts nothing either.
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert!(auto_replans(&m).is_empty());

    // Down-time: the server stops, a ticket is written into the target, no event is
    // ever seen for it. The restarted follower's handshake starts exactly one update.
    drop(state);
    let missed = target_ticket(&m, "Created while the server was down");
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 1);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    cancel(&mut tx);
    // Repeated handshakes and its own later change start nothing new.
    for _ in 0..2 {
        let mut again = WatchState::default();
        assert_eq!(step(&mut again, &mut tx).replan, AutoReplan::Idle);
    }
    feed.push(&m.target_connection(), &missed);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert_eq!(auto_replans(&m).len(), 1);

    // A reconnect: the events request fails, a ticket appears meanwhile, and the step
    // that succeeds again catches up.
    feed.failing.store(true, Ordering::SeqCst);
    assert!(step(&mut state, &mut tx).failed);
    let during_outage = target_ticket(&m, "Created during an outage");
    feed.failing.store(false, Ordering::SeqCst);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 2);
    cancel(&mut tx);
    assert_eq!(remembered().pending(), 0);
    let _ = during_outage;

    // An overflow: the same.
    target_ticket(&m, "Lost in an overflow");
    feed.overflow.store(true, Ordering::SeqCst);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    feed.overflow.store(false, Ordering::SeqCst);
    assert_eq!(auto_replans(&m).len(), 3);
    cancel(&mut tx);

    // A ticket a step names already is not new.
    let planned = target_ticket(&m, "Planned while unseen");
    m.runtime
        .readiness_define(
            &owner,
            serde_json::from_value(json!({
                "ticket": {"connection_id": m.owner_connection(), "native_id": goal.native_id},
                "target_id": id(1), "connection_id": m.target_connection(),
                "native_id": planned.id.to_string(),
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert_eq!(auto_replans(&m).len(), 3);

    // Closed meanwhile: found while the planner works it waits as pending; closed
    // before the next handshake, it is forgotten and starts nothing.
    host.set_busy(&planner, true);
    let brief = target_ticket(&m, "Closed before the planner was free");
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Deferred);
    assert_eq!(remembered().pending(), 1);
    set_status(&m, &brief, Status::Completed);
    host.set_busy(&planner, false);
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert_eq!((remembered().pending(), remembered().handed()), (0, 3));
    assert_eq!(auto_replans(&m).len(), 3);

    // Paused, a ticket appears, then resumed: the first step after seeds again and
    // starts nothing; the planner works through every open ticket then.
    placement(&m, false);
    step(&mut state, &mut tx);
    assert!(!remembered().seeded(&id(1)), "forgotten on pause");
    target_ticket(&m, "Created while paused");
    placement(&m, true);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert!(remembered().seeded(&id(1)));
    assert_eq!(auto_replans(&m).len(), 3);
}

/// HS2-2AZQD2: editing a target ticket that the seen baseline holds and no step names
/// starts no automatic re-plan, like a ticket already handed: repeated edits, a fresh
/// follower (as a restart gives) and edits in the same page as a new ticket, which
/// alone starts one update. The edit is still read, so closing it forgets it and a
/// reopened ticket starts one update.
#[test]
fn hs2_2azqd2_editing_a_seen_ticket_starts_no_replan() {
    use super::sessions::{Probe, ScriptedHost, roomy};
    let feed = Arc::new(Feed::default());
    let mut m = machine_with(10, false, unsupported, Some(feed.clone()));
    let host = Arc::new(ScriptedHost::default());
    let probe = Arc::new(Probe::default());
    probe.set(|observation| *observation = roomy());
    m.runtime = m
        .runtime
        .clone()
        .with_capacity_probe(probe)
        .with_session_host(host.clone());
    let mut rng = Rng(9_600);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let owner = m.owner.id.clone();
    let remembered = || {
        hotsheet_ticketing::orchestration::ReplanMemoryStore::new(&m.home, &owner)
            .unwrap()
            .read()
            .unwrap()
    };
    let step = |state: &mut WatchState, tx: &mut Transaction<'_>| {
        m.runtime.watch_step(&owner, &id(1), state, 8_000, tx)
    };
    let cancel = |tx: &mut Transaction<'_>| {
        m.runtime
            .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), tx)
            .unwrap();
    };
    let existing: Vec<Ticket> = (0..2)
        .map(|n| target_ticket(&m, &format!("Existing {n}")))
        .collect();
    m.runtime
        .plan_propose(
            &owner,
            serde_json::from_value(json!({"tool": "claude"})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    placement(&m, true);
    // The first step seeds the baseline with both open tickets.
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert_eq!(remembered().seen(), 2);

    // Each is edited, one twice: nothing starts, nothing is handed or pending.
    for ticket in [&existing[0], &existing[1], &existing[0]] {
        feed.push(&m.target_connection(), ticket);
        assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    }
    assert_eq!((remembered().pending(), remembered().handed()), (0, 0));
    // A fresh follower (a restart) catches up and its edits start nothing either.
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    feed.push(&m.target_connection(), &existing[1]);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert!(auto_replans(&m).is_empty());

    // Edits in the same page as a new ticket: one update, for the new ticket alone.
    let fresh = target_ticket(&m, "New beside the edits");
    feed.push(&m.target_connection(), &existing[0]);
    feed.push(&m.target_connection(), &fresh);
    feed.push(&m.target_connection(), &existing[1]);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 1);
    assert_eq!(remembered().handed(), 1);
    cancel(&mut tx);
    feed.push(&m.target_connection(), &existing[0]);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);

    // Closed (its event is read), then reopened: one update again.
    set_status(&m, &existing[0], Status::Completed);
    feed.push(&m.target_connection(), &existing[0]);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert_eq!(remembered().seen(), 2);
    set_status(&m, &existing[0], Status::NotStarted);
    feed.push(&m.target_connection(), &existing[0]);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 2);
    cancel(&mut tx);
    // Its next edit starts nothing.
    feed.push(&m.target_connection(), &existing[0]);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert_eq!(auto_replans(&m).len(), 2);
}

/// HS2-A0853J: Propose Plan for the default goal seeds the baseline with what its
/// planner reads. A ticket created after that read and before the follower's first step
/// starts one update at that step; the tickets the planner read start none, edited or
/// not. A planner that only answers as it is (the same press again) reads nothing new,
/// so it seeds nothing.
#[test]
fn hs2_a0853j_a_ticket_created_before_the_first_step_replans() {
    use super::sessions::{Probe, ScriptedHost, roomy};
    let feed = Arc::new(Feed::default());
    let mut m = machine_with(10, false, unsupported, Some(feed.clone()));
    let host = Arc::new(ScriptedHost::default());
    let probe = Arc::new(Probe::default());
    probe.set(|observation| *observation = roomy());
    m.runtime = m
        .runtime
        .clone()
        .with_capacity_probe(probe)
        .with_session_host(host.clone());
    let mut rng = Rng(9_700);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    placement(&m, true);
    let owner = m.owner.id.clone();
    let remembered = || {
        hotsheet_ticketing::orchestration::ReplanMemoryStore::new(&m.home, &owner)
            .unwrap()
            .read()
            .unwrap()
    };
    let step = |state: &mut WatchState, tx: &mut Transaction<'_>| {
        m.runtime.watch_step(&owner, &id(1), state, 8_000, tx)
    };
    let propose = |operation: &str, tx: &mut Transaction<'_>| {
        m.runtime
            .plan_propose(
                &owner,
                serde_json::from_value(json!({"tool": "claude", "operation_id": operation}))
                    .unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap()
    };
    let read = target_ticket(&m, "Read by the planner");
    let proposal = propose("press-1", &mut tx);
    assert_eq!(proposal.outcome, ProposeOutcome::Started);
    // Seeded at the press, with what the planner reads.
    assert!(remembered().seeded(&id(1)));
    assert_eq!((remembered().seen(), remembered().pending()), (1, 0));

    // Inside the window: after the planner's read, before the follower's first step.
    let missed = target_ticket(&m, "Created inside the window");
    // The same press again answers with the same planner: it read nothing new.
    assert_eq!(
        propose("press-1", &mut tx).outcome,
        ProposeOutcome::Existing
    );
    assert_eq!(remembered().seen(), 1);

    // The follower's first step (a handshake) catches up and hands it, once.
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 1);
    assert_eq!(remembered().handed(), 1);
    m.runtime
        .plan_update_cancel(&owner, &PlanUpdateRef::default(), Some(&worker()), &mut tx)
        .unwrap();
    // Its event arriving later, and edits of the ticket the planner read, start nothing.
    feed.push(&m.target_connection(), &missed);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    feed.push(&m.target_connection(), &read);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    // A restarted follower catches up and starts nothing more.
    let mut state = WatchState::default();
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Idle);
    assert_eq!(auto_replans(&m).len(), 1);
    // A ticket created afterwards is new, as before.
    let later = target_ticket(&m, "Created later");
    feed.push(&m.target_connection(), &later);
    assert_eq!(step(&mut state, &mut tx).replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 2);
}

/// HS2-04WW8B: a catch-up reads a listing longer than one page to its end, so a
/// ticket on the second page is neither missed at the seed nor counted as new later.
#[test]
fn hs2_04ww8b_a_catch_up_reads_every_page() {
    use super::sessions::{Probe, ScriptedHost, roomy};
    let feed = Arc::new(Feed::default());
    let mut m = machine_with(10, false, unsupported, Some(feed.clone()));
    let host = Arc::new(ScriptedHost::default());
    let probe = Arc::new(Probe::default());
    probe.set(|observation| *observation = roomy());
    m.runtime = m
        .runtime
        .clone()
        .with_capacity_probe(probe)
        .with_session_host(host);
    let mut rng = Rng(9_500);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let owner = m.owner.id.clone();
    let page = crate::orchestration::MAX_TARGET_TICKET_PAGE as usize;
    for n in 0..=page {
        target_ticket(&m, &format!("Existing {n}"));
    }
    m.runtime
        .plan_propose(
            &owner,
            serde_json::from_value(json!({"tool": "claude"})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    placement(&m, true);
    let mut state = WatchState::default();
    let replan = m
        .runtime
        .watch_step(&owner, &id(1), &mut state, 8_000, &mut tx)
        .replan;
    assert_eq!(replan, AutoReplan::Idle);
    let memory = hotsheet_ticketing::orchestration::ReplanMemoryStore::new(&m.home, &owner)
        .unwrap()
        .read()
        .unwrap();
    assert_eq!(memory.seen(), page + 1, "both pages listed");
    // One more, unseen: exactly one update, after a restart.
    target_ticket(&m, "Created while the server was down");
    let mut state = WatchState::default();
    let replan = m
        .runtime
        .watch_step(&owner, &id(1), &mut state, 8_000, &mut tx)
        .replan;
    assert_eq!(replan, AutoReplan::Started);
    assert_eq!(auto_replans(&m).len(), 1);
}

/// HS2-ESVYQH: a run its worker released may have had its handoff returned. A change
/// of the target's pool (the review return) or of the run's ticket (its `## Review
/// return` note) wakes the scheduler, with or without a session of the owner there;
/// neither wakes it while the run is still worked (dispatched) with a session on it.
#[test]
fn hs2_esvyqh_a_pool_change_or_a_ticket_change_wakes_a_released_run() {
    use hotsheet_ticketing::orchestration::{RunRegistry, RunUpdate};
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(
        &m,
        1,
        &[TargetAction::TicketsRead, TargetAction::WorkStart],
        &mut tx,
    );
    let orchestration = m.orchestration_ticket("Coordinate");
    let ticket = target_ticket(&m, "Handed off for review");
    let run_id = dispatch(&m, &orchestration, &ticket, "op-1", "worker-a");
    let connection = m.target_connection();
    let mut state = WatchState::default();
    let step = |state: &mut WatchState, tx: &mut Transaction<'_>| {
        m.runtime
            .watch_step(&m.owner.id, &id(1), state, 8_000, tx)
            .woke_scheduler
    };
    step(&mut state, &mut tx);
    // A session works the dispatched run: a pool change wakes nothing.
    hosted_session(&m, &id(901), Some(run_id.clone()), &mut tx);
    feed.pool_changed();
    assert!(!step(&mut state, &mut tx));
    // The worker handed off and released: each pool change and each change of the
    // run's own ticket wakes the loop.
    RunRegistry::new(&m.home)
        .update(
            &m.owner.id,
            &run_id,
            RunUpdate {
                to: Some(RunState::Intervened),
                reason: Some("claim_released".into()),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    for _ in 0..2 {
        feed.pool_changed();
        assert!(step(&mut state, &mut tx));
    }
    assert!(!step(&mut state, &mut tx), "nothing changed since");
    feed.push(&connection, &ticket);
    assert!(step(&mut state, &mut tx));
    // Another ticket of the target is no news for the released run.
    let other = target_ticket(&m, "Unrelated");
    feed.push(&connection, &other);
    assert!(!step(&mut state, &mut tx));
}

/// HS2-ASS407: the home of an unfinished run on another site of its project is
/// followed, and a change of its pool (the dispatcher's offer) or of the run's ticket in
/// the home's clone (the site's claim arriving) wakes the scheduler, whose relay tells
/// the site's session or records the acceptance. No session of the owner is on the
/// home, and the run is still worked, not released. While target 2 is not a site of
/// target 1 the same changes wake nothing; another ticket's change wakes nothing.
#[test]
fn hs2_ass407_a_home_pool_or_ticket_change_wakes_an_unfinished_site_run() {
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let actions = [TargetAction::TicketsRead, TargetAction::WorkStart];
    bind_and_allow(&m, 1, &actions, &mut tx);
    bind_and_allow(&m, 2, &actions, &mut tx);
    let orchestration = m.orchestration_ticket("Coordinate");
    let ticket = target_ticket(&m, "Worked on a site");
    m.runtime
        .run_dispatch(
            &m.owner.id,
            serde_json::from_value(json!({
                "ticket": {"connection_id": m.owner_connection(),
                    "native_id": orchestration.id.to_string()},
                "target_id": id(2), "connection_id": m.target_connection(),
                "native_id": ticket.id.to_string(), "operation_id": "op-site",
                "worker_id": "site-worker",
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let connection = m.target_connection();
    let mut state = WatchState::default();
    let step = |state: &mut WatchState, tx: &mut Transaction<'_>| {
        m.runtime.watch_step(&m.owner.id, &id(1), state, 8_000, tx)
    };
    // Target 1 is no one's home yet: nothing to follow there.
    assert!(!step(&mut state, &mut tx).active);
    assert!(
        m.runtime
            .site_handoff_watch_homes(
                &m.owner.id,
                &m.runtime.run_list(&m.owner.id, false).unwrap()
            )
            .is_empty()
    );
    let revision = m.runtime.declarations(&m.owner.id).unwrap().revision;
    m.runtime
        .request(
            "PATCH",
            &format!("/checkouts/{}/orchestration/targets/{}", m.owner.id, id(2)),
            &json!({"expected_revision": revision, "label": "Target", "site_of": id(1)}),
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        m.runtime.site_handoff_watch_homes(
            &m.owner.id,
            &m.runtime.run_list(&m.owner.id, false).unwrap()
        ),
        vec![id(1)],
        "the home of a run that is still worked is followed"
    );
    let first = step(&mut state, &mut tx);
    assert!(first.active, "{first:?}");
    assert!(!step(&mut state, &mut tx).woke_scheduler, "nothing changed");
    for _ in 0..2 {
        feed.pool_changed();
        let woken = step(&mut state, &mut tx);
        assert!(
            woken.woke_scheduler,
            "an offer in the home's pool: {woken:?}"
        );
    }
    assert!(
        !step(&mut state, &mut tx).woke_scheduler,
        "nothing changed since"
    );
    feed.push(&connection, &ticket);
    assert!(
        step(&mut state, &mut tx).woke_scheduler,
        "the site's claim reached the home's clone"
    );
    let other = target_ticket(&m, "Unrelated");
    feed.push(&connection, &other);
    assert!(!step(&mut state, &mut tx).woke_scheduler);
}

/// HS2-QY5YRN: a planned ticket's effective due date reaches the ready work from the
/// target read (its own date, else its open milestone's, in the target project's zone),
/// and a ticket edit, a milestone change and a time-zone change each re-read it from
/// the change feed, without polling.
#[test]
fn hs2_qy5yrn_due_dates_reach_ready_work_and_follow_ticket_milestone_and_zone_changes() {
    use hotsheet_ticketing::orchestration::DueSource;
    let feed = Arc::new(Feed::default());
    let m = machine_with(10, false, unsupported, Some(feed.clone()));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::TicketsRead], &mut tx);
    let mut state = WatchState::default();
    let orchestration = m.orchestration_ticket("Coordinate");
    let dated = target_ticket(&m, "Has its own date");
    let linked = target_ticket(&m, "Takes its milestone's date");
    let set = |ticket: &Ticket, patch: TicketPatch| {
        ops::update(&m.target_store, &ticket.id, NOW.into(), patch).unwrap();
    };
    set(
        &dated,
        TicketPatch {
            due_on: Some(Some("2026-12-04".into())),
            ..Default::default()
        },
    );
    let registry = hotsheet_ticketing::milestones::MilestoneRegistry::for_checkout(
        std::path::Path::new(&m.target.root),
    );
    let milestone = registry
        .create("Synthetic release", None, Some("2026-12-10"))
        .unwrap();
    set(
        &linked,
        TicketPatch {
            milestone: Some(Some(milestone.id.clone())),
            ..Default::default()
        },
    );
    let mut define = |native: &str| {
        m.runtime
            .readiness_define(
                &m.owner.id,
                serde_json::from_value(json!({
                    "ticket": {"connection_id": m.owner_connection(),
                        "native_id": orchestration.id.to_string()},
                    "target_id": id(1), "connection_id": m.target_connection(),
                    "native_id": native,
                }))
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap()
            .readiness
            .step
            .step_id
    };
    let dated_step = define(&dated.slug);
    let linked_step = define(&linked.slug);
    // (step, effective date, source, instant) of each ready item.
    type DueAnswer = (String, DueSource, i64);
    type ExpectedDue<'a> = (&'a String, Option<(&'a str, DueSource, i64)>);
    let dues = |m: &Machine, tx: &mut Transaction<'_>| -> Vec<(String, Option<DueAnswer>)> {
        let mut items: Vec<_> = m
            .runtime
            .ready_work(&m.owner.id, tx)
            .unwrap()
            .into_iter()
            .map(|item| {
                (
                    item.step_id,
                    item.due.map(|due| (due.due_on, due.source, due.at_ms)),
                )
            })
            .collect();
        items.sort();
        items
    };
    let expect = |entries: [ExpectedDue<'_>; 2]| {
        let mut entries: Vec<_> = entries
            .into_iter()
            .map(|(step, due)| {
                (
                    step.clone(),
                    due.map(|(date, source, at)| (date.to_owned(), source, at)),
                )
            })
            .collect();
        entries.sort();
        entries
    };
    // End of the day in UTC (the default zone) and in Berlin (UTC+1 in December).
    const DEC_4_UTC: i64 = 1_796_428_799_999;
    const DEC_10_UTC: i64 = DEC_4_UTC + 6 * 86_400_000;
    const HOUR: i64 = 3_600_000;
    // Defining reads both tickets: the own date and the milestone's, in UTC.
    assert_eq!(
        dues(&m, &mut tx),
        expect([
            (
                &dated_step,
                Some(("2026-12-04", DueSource::Ticket, DEC_4_UTC))
            ),
            (
                &linked_step,
                Some(("2026-12-10", DueSource::Milestone, DEC_10_UTC))
            ),
        ])
    );
    let handshake = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(handshake.refreshed, 2);
    assert!(!handshake.due_changed, "the first read changed no date");

    // The milestone moves earlier than the dated ticket's own date: the registry
    // change re-reads every planned ticket, and only a moved date counts as a change.
    registry
        .edit(
            &milestone.id,
            &hotsheet_ticketing::milestones::MilestoneEdit {
                due_on: Some(Some("2026-12-01".into())),
                ..Default::default()
            },
        )
        .unwrap();
    feed.milestones_changed();
    let moved = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!((moved.refreshed, moved.due_changed), (2, true));
    const DEC_1_UTC: i64 = DEC_4_UTC - 3 * 86_400_000;
    assert_eq!(
        dues(&m, &mut tx)[usize::from(dated_step > linked_step)].1,
        Some(("2026-12-04".to_owned(), DueSource::Ticket, DEC_4_UTC))
    );
    // The dated ticket joins the milestone too: the earlier milestone date wins.
    set(
        &dated,
        TicketPatch {
            milestone: Some(Some(milestone.id.clone())),
            ..Default::default()
        },
    );
    feed.push(&m.target_connection(), &dated);
    let joined = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!((joined.refreshed, joined.due_changed), (1, true));
    assert_eq!(
        dues(&m, &mut tx),
        expect([
            (
                &dated_step,
                Some(("2026-12-01", DueSource::Milestone, DEC_1_UTC))
            ),
            (
                &linked_step,
                Some(("2026-12-01", DueSource::Milestone, DEC_1_UTC))
            ),
        ])
    );
    // A repeated change with nothing moved re-reads and changes no date.
    feed.milestones_changed();
    let same = m
        .runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!((same.refreshed, same.due_changed), (2, false));

    // The project's time zone changes: the same dates end an hour earlier.
    hotsheet_ticketing::Settings::for_project(std::path::Path::new(&m.target.root))
        .set(
            hotsheet_ticketing::project_time_zone::TIME_ZONE_SETTING,
            json!("Europe/Berlin"),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    feed.milestones_changed();
    assert!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .due_changed
    );
    assert!(
        dues(&m, &mut tx)
            .iter()
            .all(|(_, due)| due.as_ref().map(|due| due.2) == Some(DEC_1_UTC - HOUR))
    );

    // The milestone closes: it lends no date, so the dated ticket falls back to its
    // own date and the other has none.
    registry
        .close(
            &milestone.id,
            hotsheet_ticketing::milestones::CloseReason::Completed,
        )
        .unwrap();
    feed.milestones_changed();
    m.runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(
        dues(&m, &mut tx),
        expect([
            (
                &dated_step,
                Some(("2026-12-04", DueSource::Ticket, DEC_4_UTC - HOUR))
            ),
            (&linked_step, None),
        ])
    );
    // The own date is cleared: no date at all, and a run's observation (which says
    // nothing of dates) does not bring one back.
    set(
        &dated,
        TicketPatch {
            due_on: Some(None),
            ..Default::default()
        },
    );
    feed.push(&m.target_connection(), &dated);
    m.runtime
        .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx);
    assert_eq!(
        dues(&m, &mut tx),
        expect([(&dated_step, None), (&linked_step, None)])
    );
    // Set again after being cleared (empty, then refilled).
    set(
        &dated,
        TicketPatch {
            due_on: Some(Some("2026-12-04".into())),
            ..Default::default()
        },
    );
    feed.push(&m.target_connection(), &dated);
    assert!(
        m.runtime
            .watch_step(&m.owner.id, &id(1), &mut state, 8_000, &mut tx)
            .due_changed
    );
    assert_eq!(
        dues(&m, &mut tx)[usize::from(dated_step > linked_step)].1,
        Some(("2026-12-04".to_owned(), DueSource::Ticket, DEC_4_UTC - HOUR))
    );
}

/// HS2-QY5YRN: a provider without the `due_dates` or `milestones` capability reports no
/// date of that kind to the scheduler, whatever its ticket carries; the zone is the
/// hosting project's in every case.
#[test]
fn hs2_qy5yrn_a_provider_without_the_capability_yields_no_due_date() {
    let m = machine(10, false, unsupported);
    let mut ticket = target_ticket(&m, "External-shaped ticket");
    ticket.due_on = Some("2026-12-04".into());
    ticket.milestone = Some("01ARZ3NDEKTSV4RRFFQ69G5FAV".into());
    let api = hotsheet_ticketing::ApiTicket::from_provider(&ticket, &m.target_connection(), None);
    let mut capabilities = hotsheet_ticketing::ProviderCapabilities::git();
    let full = m.runtime.hosted_due(&m.target.id, &capabilities, &api);
    assert_eq!(full.due_on.as_deref(), Some("2026-12-04"));
    assert_eq!(
        full.milestone.as_deref(),
        Some("01ARZ3NDEKTSV4RRFFQ69G5FAV")
    );
    // The registry does not name the milestone, so it lends no date.
    assert_eq!(full.milestone_due_on, None);
    assert_eq!(full.time_zone, "UTC");
    capabilities.due_dates = false;
    capabilities.milestones = false;
    let none = m.runtime.hosted_due(&m.target.id, &capabilities, &api);
    assert_eq!(
        none,
        hotsheet_ticketing::orchestration::TicketDue {
            time_zone: "UTC".into(),
            ..Default::default()
        }
    );
    assert_eq!(none.effective(), None);
}
