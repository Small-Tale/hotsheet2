//! HS2-EBHDSB run state machine and registry sequences; synthetic homes only.

use super::*;

struct Clock(std::cell::Cell<u64>);
impl crate::Clock for Clock {
    fn now_ms(&self) -> u64 {
        self.0.get()
    }
}
struct Rng(u128);
impl crate::Rng for Rng {
    fn next_u128(&mut self) -> u128 {
        self.0 += 1;
        self.0
    }
}
const OWNER: &str = "owner-0123456789ab";
fn id(value: u128) -> String {
    ulid::Ulid::from(value).to_string()
}
fn new(operation: &str, native: &str, mode: DispatchMode, worker: Option<&str>) -> NewRun {
    NewRun {
        operation_id: operation.into(),
        ticket: RunTicket {
            connection_id: "owner-source".into(),
            native_id: id(500),
        },
        target: RunTarget {
            target_id: id(1),
            connection_id: "target-source".into(),
            native_id: native.into(),
        },
        mode,
        worker_id: worker.map(Into::into),
    }
}
fn to(state: RunState, reason: &str) -> RunUpdate {
    RunUpdate {
        to: Some(state),
        reason: Some(reason.into()),
        ..RunUpdate::default()
    }
}

#[test]
fn hs2_tkqxyq_only_confirmed_placements_remain_eligible_when_the_run_ends() {
    use RunState::{Cancelled, Dispatched, Failed, Queued};

    let home = tempfile::tempdir().unwrap();
    let runs = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let (refused, _) = runs
        .begin(
            OWNER,
            new("refused", "member", DispatchMode::Direct, Some("worker")),
            None,
            &mut tx,
        )
        .unwrap();
    let refused = runs
        .update(OWNER, &refused.run_id, to(Failed, "conflict"), &mut tx)
        .unwrap();
    assert!(refused.confirmed_admission().is_none());

    let (corrected, _) = runs
        .begin(
            OWNER,
            new("corrected", "member", DispatchMode::Direct, Some("worker")),
            None,
            &mut tx,
        )
        .unwrap();
    let corrected = runs
        .update(
            OWNER,
            &corrected.run_id,
            RunUpdate {
                control: Some(RunControl::Correct),
                ..to(Dispatched, "claimed")
            },
            &mut tx,
        )
        .unwrap();
    assert!(corrected.confirmed_admission().is_none());
    runs.update(
        OWNER,
        &corrected.run_id,
        to(Cancelled, "cancelled"),
        &mut tx,
    )
    .unwrap();

    let (queued, _) = runs
        .begin(
            OWNER,
            new("accepted", "member", DispatchMode::Dispatcher, None),
            None,
            &mut tx,
        )
        .unwrap();
    runs.update(
        OWNER,
        &queued.run_id,
        to(Queued, "queued_for_dispatcher"),
        &mut tx,
    )
    .unwrap();
    let ended = runs
        .update(OWNER, &queued.run_id, to(Cancelled, "cancelled"), &mut tx)
        .unwrap();
    assert_eq!(ended.confirmed_admission().unwrap().to, Queued);
}

#[test]
fn hs2_tkqxyq_recovery_retains_the_first_confirmed_target_claim() {
    let home = tempfile::tempdir().unwrap();
    let runs = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };

    for (mode, worker, member, reason) in [
        (
            DispatchMode::Direct,
            Some("worker"),
            "direct",
            "claim_confirmed",
        ),
        (
            DispatchMode::Dispatcher,
            None,
            "dispatcher",
            "assigned_by_dispatcher",
        ),
    ] {
        let (run, _) = runs
            .begin(OWNER, new(member, member, mode, worker), None, &mut tx)
            .unwrap();
        assert!(run.confirmed_admission().is_none());
        let aligned = align(
            &run,
            &TargetFacts {
                exists: true,
                status: "started".into(),
                claimed_by: Some("worker".into()),
                lease_expires_at_ms: Some(200),
                claim_count: Some(1),
            },
            100,
        );
        assert_eq!(aligned.to, Some(RunState::Dispatched));
        assert_eq!(aligned.reason, Some(reason));
        let recovered = runs
            .update(
                OWNER,
                &run.run_id,
                RunUpdate {
                    to: aligned.to,
                    reason: aligned.reason.map(Into::into),
                    worker_id: aligned.worker_id,
                    lease_expires_at_ms: aligned.lease_expires_at_ms,
                    from_target: true,
                    ..RunUpdate::default()
                },
                &mut tx,
            )
            .unwrap();
        let admitted = recovered.confirmed_admission().unwrap();
        assert_eq!(admitted.from, Some(RunState::Requested));
        assert_eq!(admitted.to, RunState::Dispatched);
        assert_eq!(admitted.reason.as_deref(), Some(reason));
    }
}

#[test]
fn hs2_ebhdsb_every_state_edge_is_allowed_or_refused_exactly() {
    use RunState::{Cancelled, Completed, Dispatched, Failed, Intervened, Queued, Requested};
    let allowed = [
        (Requested, Queued),
        (Requested, Dispatched),
        // HS2-WBREDM: the target ticket was finished before the dispatch was recorded.
        (Requested, Completed),
        (Requested, Failed),
        (Requested, Cancelled),
        (Queued, Dispatched),
        (Queued, Completed),
        (Queued, Failed),
        (Queued, Cancelled),
        (Queued, Intervened),
        (Dispatched, Completed),
        (Dispatched, Failed),
        (Dispatched, Cancelled),
        (Dispatched, Intervened),
        (Intervened, Dispatched),
        (Intervened, Completed),
        // HS2-WBREDM: the ticket of a taken-over run disappeared from the target.
        (Intervened, Failed),
        (Intervened, Cancelled),
    ];
    for from in RunState::ALL {
        for next in RunState::ALL {
            assert_eq!(
                from.may_become(next),
                allowed.contains(&(from, next)),
                "{from:?} -> {next:?}"
            );
        }
    }
    for state in RunState::ALL {
        assert_eq!(
            state.is_terminal(),
            matches!(state, Completed | Failed | Cancelled)
        );
        assert_eq!(
            state.is_active(),
            matches!(state, Requested | Queued | Dispatched)
        );
        // HS2-0P90V8: an intervened run still owns its ticket.
        assert_eq!(
            state.holds_target(),
            matches!(state, Requested | Queued | Dispatched | Intervened)
        );
        // A finished run takes no edge at all.
        if state.is_terminal() {
            assert!(RunState::ALL.iter().all(|next| !state.may_become(*next)));
        }
    }
    // The registry enforces the same table through real updates.
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let mut counter = 0;
    for from in RunState::ALL {
        for next in RunState::ALL {
            counter += 1;
            let (run, _) = registry
                .begin(
                    OWNER,
                    new(
                        &format!("op-{counter}"),
                        &format!("t{counter}"),
                        DispatchMode::Direct,
                        Some(&format!("worker-{counter}")),
                    ),
                    None,
                    &mut tx,
                )
                .unwrap();
            // Walk to `from` along allowed edges.
            let path: &[RunState] = match from {
                Requested => &[],
                Queued => &[Queued],
                Dispatched => &[Dispatched],
                Completed => &[Dispatched, Completed],
                Failed => &[Failed],
                Cancelled => &[Cancelled],
                Intervened => &[Dispatched, Intervened],
            };
            for step in path {
                registry
                    .update(OWNER, &run.run_id, to(*step, "setup"), &mut tx)
                    .unwrap();
            }
            let result = registry.update(OWNER, &run.run_id, to(next, "edge"), &mut tx);
            if from == next && !from.is_terminal() {
                // Same state: an update, not a transition, and not an error.
                assert_eq!(result.unwrap().state, from);
            } else if from.is_terminal() {
                assert!(matches!(
                    result,
                    Err(OrchestrationError::Run(RunError::NotActive))
                ));
            } else if allowed.contains(&(from, next)) {
                assert_eq!(result.unwrap().state, next);
            } else {
                assert!(
                    matches!(
                        result,
                        Err(OrchestrationError::Run(RunError::InvalidTransition))
                    ),
                    "{from:?} -> {next:?}"
                );
                assert_eq!(registry.get(OWNER, &run.run_id).unwrap().state, from);
            }
        }
    }
}

#[test]
fn hs2_ebhdsb_duplicate_busy_and_conflicting_dispatches() {
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    assert!(registry.list(OWNER, false).unwrap().is_empty());
    assert!(std::fs::read_dir(home.path()).unwrap().next().is_none());
    let (first, created) = registry
        .begin(
            OWNER,
            new("op-1", "t1", DispatchMode::Direct, Some("worker-1")),
            Some("scheduler".into()),
            &mut tx,
        )
        .unwrap();
    assert!(created);
    assert_eq!(first.state, RunState::Requested);
    assert_eq!(first.history.len(), 1);
    assert_eq!(first.history[0].actor_id.as_deref(), Some("scheduler"));
    let path = home.path().join("orchestration-runs.json");
    let bytes = std::fs::read(&path).unwrap();
    // The same operation again is the same run and writes nothing.
    clock.0.set(200);
    let (again, created) = registry
        .begin(
            OWNER,
            new("op-1", "t1", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx,
        )
        .unwrap();
    assert!(!created);
    assert_eq!(again, first);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    // The same operation id for anything else conflicts.
    for different in [
        new("op-1", "t2", DispatchMode::Direct, Some("worker-1")),
        new("op-1", "t1", DispatchMode::Direct, Some("worker-2")),
        new("op-1", "t1", DispatchMode::Dispatcher, None),
    ] {
        assert!(matches!(
            registry.begin(OWNER, different, None, &mut tx),
            Err(OrchestrationError::Conflict)
        ));
    }
    // One active run per target ticket, whatever the operation or worker.
    for other in [
        new("op-2", "t1", DispatchMode::Direct, Some("worker-2")),
        new("op-3", "t1", DispatchMode::Dispatcher, None),
    ] {
        assert!(matches!(
            registry.begin(OWNER, other, None, &mut tx),
            Err(OrchestrationError::Run(RunError::TargetActive))
        ));
    }
    // A worker with an active direct run on this target is busy for another ticket.
    assert!(matches!(
        registry.begin(
            OWNER,
            new("op-4", "t2", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx
        ),
        Err(OrchestrationError::Run(RunError::WorkerBusy))
    ));
    // Another worker, another owner and the dispatcher path are unaffected.
    registry
        .begin(
            OWNER,
            new("op-5", "t2", DispatchMode::Direct, Some("worker-2")),
            None,
            &mut tx,
        )
        .unwrap();
    registry
        .begin(
            "other-0123456789ab",
            new("op-1", "t1", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx,
        )
        .unwrap();
    let (queued, _) = registry
        .begin(
            OWNER,
            new("op-6", "t3", DispatchMode::Dispatcher, None),
            None,
            &mut tx,
        )
        .unwrap();
    // A dispatcher run learns its worker later; a retry is still the same run.
    registry
        .update(
            OWNER,
            &queued.run_id,
            RunUpdate {
                to: Some(RunState::Queued),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    registry
        .update(
            OWNER,
            &queued.run_id,
            RunUpdate {
                to: Some(RunState::Dispatched),
                worker_id: Some("pool-worker".into()),
                lease_expires_at_ms: Some(Some(9_000)),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    let (retried, created) = registry
        .begin(
            OWNER,
            new("op-6", "t3", DispatchMode::Dispatcher, None),
            None,
            &mut tx,
        )
        .unwrap();
    assert!(!created);
    assert_eq!(retried.worker_id.as_deref(), Some("pool-worker"));
    // Once the first run finishes, its ticket and worker are free again.
    registry
        .update(
            OWNER,
            &first.run_id,
            to(RunState::Failed, "target_conflict"),
            &mut tx,
        )
        .unwrap();
    registry
        .begin(
            OWNER,
            new("op-7", "t1", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx,
        )
        .unwrap();
    assert_eq!(registry.list(OWNER, true).unwrap().len(), 3);
    assert_eq!(registry.list(OWNER, false).unwrap().len(), 4);
    // Mode and worker must agree, and nothing is written for an invalid request.
    let count = registry.list(OWNER, false).unwrap().len();
    for invalid in [
        new("op-8", "t8", DispatchMode::Direct, None),
        new("op-8", "t8", DispatchMode::Dispatcher, Some("worker-1")),
        new("op 8", "t8", DispatchMode::Direct, Some("worker-1")),
        new("op-8", "a/b", DispatchMode::Direct, Some("worker-1")),
        new("op-8", "t8", DispatchMode::Direct, Some("bad worker")),
    ] {
        assert!(matches!(
            registry.begin(OWNER, invalid, None, &mut tx),
            Err(OrchestrationError::Invalid(_))
        ));
    }
    assert_eq!(registry.list(OWNER, false).unwrap().len(), count);
}

/// HS2-0P90V8: an intervened run (its worker let the ticket go) still owns its
/// ticket: no second run starts there, through any operation, worker or mode, until
/// the run is handed back, corrected, cancelled or finished. Its worker is free.
#[test]
fn hs2_0p90v8_an_intervened_run_still_holds_its_ticket() {
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let second_runs = [
        new("op-2", "t1", DispatchMode::Direct, Some("worker-2")),
        new("op-3", "t1", DispatchMode::Direct, Some("worker-1")),
        new("op-4", "t1", DispatchMode::Dispatcher, None),
    ];
    let refused = |registry: &RunRegistry, tx: &mut Transaction<'_>| {
        for other in second_runs.clone() {
            assert!(matches!(
                registry.begin(OWNER, other, None, tx),
                Err(OrchestrationError::Run(RunError::TargetActive))
            ));
        }
    };
    let (first, _) = registry
        .begin(
            OWNER,
            new("op-1", "t1", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx,
        )
        .unwrap();
    for (state, reason) in [
        (RunState::Dispatched, "claim_confirmed"),
        (RunState::Intervened, "claim_released"),
    ] {
        registry
            .update(OWNER, &first.run_id, to(state, reason), &mut tx)
            .unwrap();
        refused(&registry, &mut tx);
    }
    // Listed as unfinished: `--active` leaves out finished runs only.
    let active = registry.list(OWNER, true).unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].state, RunState::Intervened);
    // The same operation is still the same run, not a second one.
    let (again, created) = registry
        .begin(
            OWNER,
            new("op-1", "t1", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx,
        )
        .unwrap();
    assert!(!created);
    assert_eq!(again.run_id, first.run_id);
    // Its worker let go, so it may take another ticket.
    registry
        .begin(
            OWNER,
            new("op-5", "t2", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx,
        )
        .unwrap();
    // Handed back and let go again (repeated): still held.
    for (state, reason) in [
        (RunState::Dispatched, "claim_confirmed"),
        (RunState::Intervened, "handed_off"),
        (RunState::Dispatched, "claim_confirmed"),
        (RunState::Intervened, "claim_taken"),
    ] {
        registry
            .update(OWNER, &first.run_id, to(state, reason), &mut tx)
            .unwrap();
        refused(&registry, &mut tx);
    }
    // A person cancels it: the ticket is free again, exactly once.
    registry
        .update(
            OWNER,
            &first.run_id,
            to(RunState::Cancelled, "operator_fix"),
            &mut tx,
        )
        .unwrap();
    let (next, created) = registry
        .begin(OWNER, second_runs[0].clone(), None, &mut tx)
        .unwrap();
    assert!(created);
    assert!(matches!(
        registry.begin(OWNER, second_runs[2].clone(), None, &mut tx),
        Err(OrchestrationError::Run(RunError::TargetActive))
    ));
    // The new run is let go and then completed by the ticket: free again.
    for (state, reason) in [
        (RunState::Dispatched, "claim_confirmed"),
        (RunState::Intervened, "claim_released"),
        (RunState::Completed, "ticket_completed"),
    ] {
        registry
            .update(OWNER, &next.run_id, to(state, reason), &mut tx)
            .unwrap();
    }
    registry
        .begin(OWNER, second_runs[2].clone(), None, &mut tx)
        .unwrap();
    // The other ticket's run and the new dispatcher run.
    assert_eq!(registry.list(OWNER, true).unwrap().len(), 2);
}

#[test]
fn hs2_ebhdsb_history_keeps_repeated_and_reversed_transitions() {
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let (run, _) = registry
        .begin(
            OWNER,
            new("op-1", "t1", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx,
        )
        .unwrap();
    let dispatched = registry
        .update(
            OWNER,
            &run.run_id,
            RunUpdate {
                lease_expires_at_ms: Some(Some(5_000)),
                ..to(RunState::Dispatched, "claimed")
            },
            &mut tx,
        )
        .unwrap();
    assert_eq!(dispatched.lease_expires_at_ms, Some(5_000));
    // A renewal updates the lease without a history entry.
    clock.0.set(300);
    let renewed = registry
        .update(
            OWNER,
            &run.run_id,
            RunUpdate {
                to: Some(RunState::Dispatched),
                lease_expires_at_ms: Some(Some(8_000)),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    assert_eq!(renewed.lease_expires_at_ms, Some(8_000));
    assert_eq!(renewed.history.len(), 2);
    assert_eq!(renewed.updated_at_ms, 300);
    // An identical update writes nothing.
    let bytes = std::fs::read(home.path().join("orchestration-runs.json")).unwrap();
    clock.0.set(400);
    registry
        .update(
            OWNER,
            &run.run_id,
            RunUpdate {
                to: Some(RunState::Dispatched),
                lease_expires_at_ms: Some(Some(8_000)),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        std::fs::read(home.path().join("orchestration-runs.json")).unwrap(),
        bytes
    );
    // Taken over, handed back, taken over again: every reversal is kept in order.
    for _ in 0..2 {
        let taken = registry
            .update(
                OWNER,
                &run.run_id,
                to(RunState::Intervened, "claim_lost"),
                &mut tx,
            )
            .unwrap();
        // Leaving `dispatched` drops the lease the run no longer holds.
        assert_eq!(taken.lease_expires_at_ms, None);
        registry
            .update(
                OWNER,
                &run.run_id,
                RunUpdate {
                    lease_expires_at_ms: Some(Some(9_000)),
                    ..to(RunState::Dispatched, "handed_back")
                },
                &mut tx,
            )
            .unwrap();
    }
    // A cancel that could not reach the target is remembered until the run ends.
    let pending = registry
        .update(
            OWNER,
            &run.run_id,
            RunUpdate {
                cancel_requested: Some(true),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    assert!(pending.cancel_requested);
    let done = registry
        .update(
            OWNER,
            &run.run_id,
            to(RunState::Cancelled, "released"),
            &mut tx,
        )
        .unwrap();
    assert!(!done.cancel_requested);
    let states: Vec<_> = done.history.iter().map(|entry| entry.to).collect();
    use RunState::{Cancelled, Dispatched, Intervened, Requested};
    assert_eq!(
        states,
        [
            Requested, Dispatched, Intervened, Dispatched, Intervened, Dispatched, Cancelled
        ]
    );
    assert_eq!(done.history[2].from, Some(Dispatched));
    assert_eq!(done.history[2].reason.as_deref(), Some("claim_lost"));
    // History is bounded but always keeps how the run began.
    let (long, _) = registry
        .begin(
            OWNER,
            new("op-2", "t2", DispatchMode::Direct, Some("worker-2")),
            Some("first-actor".into()),
            &mut tx,
        )
        .unwrap();
    registry
        .update(
            OWNER,
            &long.run_id,
            to(RunState::Dispatched, "claimed"),
            &mut tx,
        )
        .unwrap();
    for _ in 0..MAX_RUN_HISTORY {
        registry
            .update(
                OWNER,
                &long.run_id,
                to(RunState::Intervened, "claim_lost"),
                &mut tx,
            )
            .unwrap();
        registry
            .update(
                OWNER,
                &long.run_id,
                to(RunState::Dispatched, "handed_back"),
                &mut tx,
            )
            .unwrap();
    }
    let long = registry.get(OWNER, &long.run_id).unwrap();
    assert_eq!(long.history.len(), MAX_RUN_HISTORY);
    assert_eq!(long.history[0].to, Requested);
    assert_eq!(long.history[0].actor_id.as_deref(), Some("first-actor"));
    // HS2-TKQXYQ: the placement acknowledgement survives eviction of older controls.
    assert_eq!(
        long.confirmed_admission().unwrap().reason.as_deref(),
        Some("claimed")
    );
    // Free text is refused; reasons are codes.
    assert!(matches!(
        registry.update(
            OWNER,
            &long.run_id,
            to(RunState::Failed, "the worker gave up"),
            &mut tx
        ),
        Err(OrchestrationError::Invalid(_))
    ));
    // Unknown runs and other owners are not found.
    assert!(matches!(
        registry.get(OWNER, &id(999)),
        Err(OrchestrationError::Run(RunError::NotFound))
    ));
    assert!(matches!(
        registry.update(
            "other-0123456789ab",
            &long.run_id,
            to(RunState::Failed, "x"),
            &mut tx
        ),
        Err(OrchestrationError::Run(RunError::NotFound))
    ));
}

#[test]
fn hs2_ebhdsb_capacity_forgets_finished_runs_and_data_fails_closed() {
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let mut ids = Vec::new();
    for index in 0..MAX_RUNS {
        let (run, _) = registry
            .begin(
                OWNER,
                new(
                    &format!("op-{index}"),
                    &format!("t{index}"),
                    DispatchMode::Dispatcher,
                    None,
                ),
                None,
                &mut tx,
            )
            .unwrap();
        ids.push(run.run_id);
    }
    // Full of active runs: a new one is refused rather than forgetting live work.
    assert!(matches!(
        registry.begin(
            OWNER,
            new("op-more", "t-more", DispatchMode::Dispatcher, None),
            None,
            &mut tx
        ),
        Err(OrchestrationError::Capacity)
    ));
    registry
        .update(OWNER, &ids[3], to(RunState::Cancelled, "released"), &mut tx)
        .unwrap();
    registry
        .begin(
            OWNER,
            new("op-more", "t-more", DispatchMode::Dispatcher, None),
            None,
            &mut tx,
        )
        .unwrap();
    let runs = registry.list(OWNER, false).unwrap();
    assert_eq!(runs.len(), MAX_RUNS);
    assert!(runs.iter().all(|run| run.run_id != ids[3]));
    assert!(runs.iter().all(|run| run.state.is_active()));
    let path = home.path().join("orchestration-runs.json");
    for bytes in [&b"{nope"[..], &br#"{"schema_version":2,"runs":[]}"#[..]] {
        std::fs::write(&path, bytes).unwrap();
        assert!(registry.list(OWNER, false).is_err());
        assert!(
            registry
                .begin(
                    OWNER,
                    new("op-x", "tx", DispatchMode::Dispatcher, None),
                    None,
                    &mut tx
                )
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

/// HS2-7QHWHJ: the last confirmed observation never moves backwards, and an outage
/// keeps the time it began.
#[test]
fn hs2_7qhwhj_observation_keeps_the_newest_read_and_when_an_outage_began() {
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let (run, _) = registry
        .begin(
            OWNER,
            new("op-1", "t1", DispatchMode::Direct, Some("worker-1")),
            None,
            &mut tx,
        )
        .unwrap();
    let seen = |at_ms, status: &str| RunUpdate {
        observed: Some(RunObservation {
            at_ms,
            status: status.into(),
            started_phase: None,
            claimed_by: Some("worker-1".into()),
            lease_expires_at_ms: Some(9_000),
            claim_count: None,
        }),
        ..RunUpdate::default()
    };
    let first = registry
        .update(OWNER, &run.run_id, seen(500, "started"), &mut tx)
        .unwrap();
    assert_eq!(first.observed.as_ref().unwrap().status, "started");
    // A late read from before the stored one changes nothing.
    let bytes = std::fs::read(home.path().join("orchestration-runs.json")).unwrap();
    let late = registry
        .update(OWNER, &run.run_id, seen(400, "not_started"), &mut tx)
        .unwrap();
    assert_eq!(late.observed, first.observed);
    assert_eq!(
        std::fs::read(home.path().join("orchestration-runs.json")).unwrap(),
        bytes
    );
    let newer = registry
        .update(OWNER, &run.run_id, seen(600, "completed"), &mut tx)
        .unwrap();
    assert_eq!(newer.observed.as_ref().unwrap().at_ms, 600);
    assert!(
        first
            .observed
            .as_ref()
            .unwrap()
            .same_facts(&late.observed.unwrap())
    );
    assert!(
        !first
            .observed
            .unwrap()
            .same_facts(newer.observed.as_ref().unwrap())
    );
    // An outage records when it began; repeated failures keep that time and reason.
    let down = |since_ms, reason: &str| RunUpdate {
        unreachable: Some(Some(RunUnreachable {
            since_ms,
            reason: reason.into(),
        })),
        ..RunUpdate::default()
    };
    registry
        .update(OWNER, &run.run_id, down(700, "unreachable"), &mut tx)
        .unwrap();
    let still = registry
        .update(OWNER, &run.run_id, down(900, "unauthorized"), &mut tx)
        .unwrap();
    assert_eq!(
        still.unreachable,
        Some(RunUnreachable {
            since_ms: 700,
            reason: "unreachable".into()
        })
    );
    // The stale observation is kept while the target is down.
    assert_eq!(still.observed.as_ref().unwrap().at_ms, 600);
    let back = registry
        .update(
            OWNER,
            &run.run_id,
            RunUpdate {
                unreachable: Some(None),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    assert_eq!(back.unreachable, None);
    // Free text is refused in an observation too.
    assert!(matches!(
        registry.update(OWNER, &run.run_id, seen(800, "in progress"), &mut tx),
        Err(OrchestrationError::Invalid(_))
    ));
}

/// HS2-68DWAM: a stored reconciliation describes the state it was assessed on. Every
/// transition, not only a final one, supersedes it; an update that carries a new
/// outcome stores it for the new state; an update that changes no state keeps it; and
/// an unchanged outcome is not rewritten. Walked over every allowed edge from a
/// reconciled run, and as a repeated and empty-then-refilled sequence.
#[test]
fn hs2_68dwam_a_transition_supersedes_the_stored_reconciliation() {
    use RunState::{Cancelled, Completed, Dispatched, Failed, Intervened, Queued, Requested};
    let outcome = |at_ms, disposition| RunReconciliation {
        at_ms,
        disposition,
        findings: Vec::new(),
    };
    let reconciled = |disposition| RunUpdate {
        reconciliation: Some(outcome(150, disposition)),
        ..RunUpdate::default()
    };
    // Each edge from a state the run can be reconciled in, with the path to reach it.
    let edges: [(&[RunState], RunState); 9] = [
        (&[], Queued),
        (&[], Dispatched),
        (&[], Failed),
        (&[Queued], Dispatched),
        (&[Queued], Intervened),
        (&[Queued], Cancelled),
        (&[Dispatched], Intervened),
        (&[Dispatched], Completed),
        (&[Dispatched, Intervened], Dispatched),
    ];
    for (n, (path, next)) in edges.iter().enumerate() {
        let home = tempfile::tempdir().unwrap();
        let registry = RunRegistry::new(home.path());
        let clock = Clock(100.into());
        let mut rng = Rng(1);
        let mut tx = Transaction {
            clock: &clock,
            rng: &mut rng,
        };
        let (run, _) = registry
            .begin(
                OWNER,
                new(&format!("op-{n}"), "t1", DispatchMode::Dispatcher, None),
                None,
                &mut tx,
            )
            .unwrap();
        let mut from = Requested;
        for state in *path {
            registry
                .update(OWNER, &run.run_id, to(*state, "step"), &mut tx)
                .unwrap();
            from = *state;
        }
        let stored = registry
            .update(
                OWNER,
                &run.run_id,
                reconciled(Disposition::WaitForDispatcher),
                &mut tx,
            )
            .unwrap();
        assert!(stored.reconciliation.is_some(), "{from:?}");
        // A non-state update keeps it.
        let kept = registry
            .update(
                OWNER,
                &run.run_id,
                RunUpdate {
                    cancel_requested: Some(false),
                    ..RunUpdate::default()
                },
                &mut tx,
            )
            .unwrap();
        assert_eq!(kept.reconciliation, stored.reconciliation, "{from:?}");
        let moved = registry
            .update(OWNER, &run.run_id, to(*next, "synced"), &mut tx)
            .unwrap();
        assert_eq!(moved.state, *next);
        assert_eq!(moved.reconciliation, None, "{from:?} -> {next:?}");
    }

    // One run: reconciled, moved on, reconciled again, repeated, then a transition
    // that carries its own outcome.
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let (run, _) = registry
        .begin(
            OWNER,
            new("op-seq", "t1", DispatchMode::Dispatcher, None),
            None,
            &mut tx,
        )
        .unwrap();
    registry
        .update(OWNER, &run.run_id, to(Queued, "queued"), &mut tx)
        .unwrap();
    registry
        .update(
            OWNER,
            &run.run_id,
            reconciled(Disposition::WaitForDispatcher),
            &mut tx,
        )
        .unwrap();
    let dispatched = registry
        .update(OWNER, &run.run_id, to(Dispatched, "assigned"), &mut tx)
        .unwrap();
    assert_eq!(dispatched.reconciliation, None);
    // Refilled for the new state; the same outcome reached later keeps its first time
    // and rewrites nothing.
    clock.0.set(200);
    let refilled = registry
        .update(
            OWNER,
            &run.run_id,
            reconciled(Disposition::Continue),
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        refilled.reconciliation,
        Some(outcome(150, Disposition::Continue))
    );
    let bytes = std::fs::read(home.path().join("orchestration-runs.json")).unwrap();
    let again = registry
        .update(
            OWNER,
            &run.run_id,
            RunUpdate {
                reconciliation: Some(outcome(300, Disposition::Continue)),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    assert_eq!(again.reconciliation, refilled.reconciliation);
    assert_eq!(
        std::fs::read(home.path().join("orchestration-runs.json")).unwrap(),
        bytes
    );
    // A transition carrying an outcome stores that outcome, for the new state.
    let intervened = registry
        .update(
            OWNER,
            &run.run_id,
            RunUpdate {
                to: Some(Intervened),
                reason: Some("released".into()),
                reconciliation: Some(outcome(400, Disposition::NeedsAttention)),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        intervened.reconciliation,
        Some(outcome(400, Disposition::NeedsAttention))
    );
}

/// HS2-EZV83C: the operation lock on one run excludes every other holder until it is
/// dropped, is reentrant on its own thread, and leaves other runs' stripes alone.
#[test]
fn hs2_ezv83c_run_operation_lock_excludes_and_is_reentrant() {
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let run = id(42);
    let stripe = super::runs::operation_stripe(OWNER, &run);
    let lock_path = home.path().join(format!(
        "orchestration-run-operations/{stripe:02}.json.lock"
    ));
    let free = || {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        crate::FileLock::try_acquire(file).unwrap().is_some()
    };
    // The stripe is stable: the same run always maps to the same lock file.
    assert_eq!(stripe, super::runs::operation_stripe(OWNER, &run));
    assert!(stripe < RUN_OPERATION_STRIPES);

    let outer = registry.operation_lock(OWNER, &run).unwrap();
    assert!(outer.is_outermost());
    assert!(!free(), "a held run lock excludes another holder");
    // Repeated on the same thread: no self-deadlock, and the inner guard does not
    // release what the outer one holds.
    let inner = registry.operation_lock(OWNER, &run).unwrap();
    assert!(!inner.is_outermost());
    drop(inner);
    assert!(!free());
    // Another thread waits for the holder rather than going ahead.
    let (sender, receiver) = std::sync::mpsc::channel();
    let other = {
        let registry = registry.clone();
        let run = run.clone();
        std::thread::spawn(move || {
            let guard = registry.operation_lock(OWNER, &run).unwrap();
            sender.send(guard.is_outermost()).unwrap();
        })
    };
    assert!(receiver.try_recv().is_err());
    drop(outer);
    assert!(
        receiver.recv().unwrap(),
        "the waiter takes the lock once it is free"
    );
    other.join().unwrap();
    assert!(free(), "dropping every guard releases the lock");
    // Empty then refill: the lock is taken again after a full release.
    let again = registry.operation_lock(OWNER, &run).unwrap();
    assert!(again.is_outermost());
    drop(again);
    assert!(free());
    // Malformed identifiers never name a lock file.
    assert!(registry.operation_lock("../escape", &run).is_err());
    assert!(registry.operation_lock(OWNER, "../escape").is_err());
}

/// HS2-9EJ4VX: an outcome carries the run as it was assessed on, and is stored only if the
/// run is still that way under the lock. A state change, or a control action that only
/// adds a history entry, in between drops it; an unchanged run stores it.
#[test]
fn hs2_9ej4vx_an_outcome_assessed_on_an_earlier_run_is_dropped() {
    let home = tempfile::tempdir().unwrap();
    let registry = RunRegistry::new(home.path());
    let clock = Clock(100.into());
    let mut rng = Rng(1);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let (run, _) = registry
        .begin(
            OWNER,
            new("op-1", "t1", DispatchMode::Dispatcher, None),
            None,
            &mut tx,
        )
        .unwrap();
    let outcome = |disposition| RunReconciliation {
        at_ms: 150,
        disposition,
        findings: Vec::new(),
    };
    let assessed = |run: &Run, disposition| RunUpdate {
        reconciliation: Some(outcome(disposition)),
        reconciliation_basis: Some(RunReconciliationBasis::of(run)),
        ..RunUpdate::default()
    };
    // Assessed on `requested`, but the run moved to `queued` before the store.
    let snapshot = registry.get(OWNER, &run.run_id).unwrap();
    registry
        .update(OWNER, &run.run_id, to(RunState::Queued, "step"), &mut tx)
        .unwrap();
    let dropped = registry
        .update(
            OWNER,
            &run.run_id,
            assessed(&snapshot, Disposition::NeedsAttention),
            &mut tx,
        )
        .unwrap();
    assert_eq!(dropped.state, RunState::Queued);
    assert_eq!(dropped.reconciliation, None);
    // Assessed on the run as it is now: stored.
    let current = registry.get(OWNER, &run.run_id).unwrap();
    let stored = registry
        .update(
            OWNER,
            &run.run_id,
            assessed(&current, Disposition::WaitForDispatcher),
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        stored.reconciliation.map(|found| found.disposition),
        Some(Disposition::WaitForDispatcher)
    );
    // A control action that keeps the state but adds a history entry also moves it on.
    let before_pause = registry.get(OWNER, &run.run_id).unwrap();
    registry
        .update(
            OWNER,
            &run.run_id,
            RunUpdate {
                control: Some(RunControl::Pause),
                paused: Some(Some(RunPause {
                    since_ms: 120,
                    reason: None,
                    actor_id: None,
                })),
                ..RunUpdate::default()
            },
            &mut tx,
        )
        .unwrap();
    let kept = registry
        .update(
            OWNER,
            &run.run_id,
            assessed(&before_pause, Disposition::NeedsAttention),
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        kept.reconciliation.map(|found| found.disposition),
        Some(Disposition::WaitForDispatcher),
        "the stale outcome neither replaces nor clears the stored one"
    );
}
