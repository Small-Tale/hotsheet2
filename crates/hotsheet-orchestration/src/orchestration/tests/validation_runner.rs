//! HS2-M7EV18: a hosted validation step runs in a detached runner process (the built
//! `hotsheet-cli`), so it finishes and is collected after the hosting process
//! restarts, never runs twice, can be cancelled from a new host process, and reads
//! as lost when its runner dies. Synthetic commands only.
use std::time::{Duration, Instant};

use hotsheet_ticketing::orchestration::{ExecutionEnd, HostedValidationRegistry, ValidationCheck};

use super::tickets::{machine, unsupported};
use super::*;
use crate::orchestration::step_process::process_started;
use crate::orchestration::validation::{
    HostedExecutionState, HostedValidationCancel, HostedValidationStart, forget_executions,
};

/// SHA-256 of the two bytes `ok`.
const OK_SHA256: &str = "2689367b205c16ce32ed4200942b8b8b1e262dfc70d9bc9fbc77c49699a4f1df";

/// One step that runs the portable fixture program's script `flags`. HS2-CS791H: never a
/// `sh` wait loop; a held `--wait-file` gives up once this test process exits or its
/// directory is removed (as it is when the test fails), so no held step outlives its test.
fn start(n: u128, flags: &str, wait_ms: u64) -> HostedValidationStart {
    HostedValidationStart {
        execution_id: id(n),
        check: ValidationCheck::Command {
            program: fixture_program::path(),
            args: vec!["--run".into(), fixture_program::owned(flags)],
        },
        timeout_seconds: 60,
        wait_ms,
    }
}

fn lines(path: &Path) -> usize {
    std::fs::read_to_string(path).map_or(0, |text| text.lines().count())
}

#[test]
fn hs2_m7ev18_a_detached_step_outlives_its_host_process_and_runs_once() {
    let m = machine(10, false, unsupported);
    let runtime = m.runtime.clone().with_detached_validation();
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let checkout = m.target.id.clone();
    let root = Path::new(&m.target.root).to_path_buf();
    let run_marker = root.join("runs");
    let registry = HostedValidationRegistry::new(&m.home);
    let held = "--append runs x --wait-file go --print-template ok";

    // It runs in another process than this host. Its recorded PID can precede the shell's
    // first write, so wait for both under the same deadline (HS2-J4GCHP).
    let running = runtime
        .hosted_validation_start(&checkout, start(80, held, 0), &mut tx)
        .unwrap();
    assert_eq!(running.state, HostedExecutionState::Running);
    let deadline = Instant::now() + Duration::from_secs(60);
    let step = loop {
        let record = registry.record(&checkout, &id(80)).unwrap().unwrap();
        if let Some(process) = record
            .process
            .filter(|process| process.pid != process.host_pid && lines(&run_marker) > 0)
        {
            break process;
        }
        assert!(
            Instant::now() < deadline,
            "the step did not publish its process and run marker: {record:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_ne!(
        step.host_pid,
        std::process::id(),
        "a runner process hosts it"
    );
    assert_eq!(lines(&run_marker), 1);

    // The hosting process restarts: a new host still sees it running, not lost.
    forget_executions();
    let after_restart = runtime.hosted_validation(&checkout, &id(80), 0).unwrap();
    assert_eq!(after_restart.state, HostedExecutionState::Running);
    // Starting the same id again starts nothing.
    let again = runtime
        .hosted_validation_start(&checkout, start(80, held, 0), &mut tx)
        .unwrap();
    assert_eq!(again.state, HostedExecutionState::Running);
    // A second runner of the same id finds nothing to claim.
    assert!(matches!(
        crate::orchestration::run_validation_step(&m.home, &checkout, &id(80)),
        Err(OrchestrationError::NotFound)
    ));
    // It ends by itself and the new host collects the result.
    std::fs::write(root.join("go"), "").unwrap();
    let finished = runtime
        .hosted_validation(&checkout, &id(80), MAX_VALIDATION_WAIT_MS)
        .unwrap();
    assert_eq!(
        finished.state,
        HostedExecutionState::Finished,
        "{finished:?}"
    );
    let outcome = finished.outcome.unwrap();
    assert_eq!(outcome.exit_code, Some(0));
    assert_eq!(outcome.stdout.unwrap().sha256, OK_SHA256);
    assert_eq!(lines(&run_marker), 1, "it ran once");
    std::fs::remove_file(root.join("go")).unwrap();

    // A host process that restarted cancels a step its runner still runs.
    runtime
        .hosted_validation_start(&checkout, start(81, held, 0), &mut tx)
        .unwrap();
    forget_executions();
    let cancelled = runtime
        .hosted_validation_cancel(
            &checkout,
            HostedValidationCancel {
                execution_id: id(81),
                wait_ms: MAX_VALIDATION_WAIT_MS,
            },
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        cancelled.state,
        HostedExecutionState::Finished,
        "{cancelled:?}"
    );
    assert_eq!(cancelled.outcome.unwrap().end, ExecutionEnd::Cancelled);

    // The runner dies mid-step: the attempt is lost, and the orphaned step is stopped.
    runtime
        .hosted_validation_start(&checkout, start(82, held, 0), &mut tx)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let step = loop {
        let record = registry.record(&checkout, &id(82)).unwrap().unwrap();
        if let Some(process) = record
            .process
            .filter(|process| process.pid != process.host_pid)
        {
            break process;
        }
        assert!(
            Instant::now() < deadline,
            "the runner never launched the step: {record:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    // SAFETY: plain integers; the pid is the runner this test started, still running.
    unsafe {
        libc::kill(libc::pid_t::try_from(step.host_pid).unwrap(), libc::SIGKILL);
    }
    let lost = runtime
        .hosted_validation(&checkout, &id(82), MAX_VALIDATION_WAIT_MS)
        .unwrap();
    assert_eq!(lost.state, HostedExecutionState::Unknown, "{lost:?}");
    assert_eq!(runtime.reap_orphaned_validations(), 1);
    let deadline = Instant::now() + Duration::from_secs(5);
    while process_started(step.pid).is_some() {
        assert!(Instant::now() < deadline, "the orphaned step kept running");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn hs2_bwapsx_a_detached_runner_is_shown_among_the_machines_jobs() {
    use hotsheet_jobs::{JobStore, ProducerFamily, Status};
    let m = machine(10, false, unsupported);
    let runtime = m.runtime.clone().with_detached_validation();
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let checkout = m.target.id.clone();
    let root = Path::new(&m.target.root).to_path_buf();
    let store = JobStore::at(&m.home);
    let job_of = |execution: &str| {
        store
            .list(&checkout)
            .unwrap()
            .jobs
            .into_iter()
            .find(|job| job.external.as_ref().is_some_and(|e| e.id == execution))
    };
    let held = "--wait-file go --exit 3";
    runtime
        .hosted_validation_start(&checkout, start(90, held, 0), &mut tx)
        .unwrap();
    // While the step runs, its runner holds a running owned Job of its own kind.
    let deadline = Instant::now() + Duration::from_secs(60);
    let running = loop {
        if let Some(job) = job_of(&id(90)).filter(|job| job.status == Status::Running) {
            break job;
        }
        assert!(Instant::now() < deadline, "the runner never showed a Job");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        (
            running.kind.family,
            running.kind.name.as_str(),
            running.title.as_str()
        ),
        (ProducerFamily::Owned, "validation-step", "Validation step")
    );
    assert!(running.lease.is_some());
    // It ends; the Job ends with the step's end, by codes and numbers only.
    std::fs::write(root.join("go"), "").unwrap();
    // HS2-WD475E: one read waits a bounded time; the same read again waits further,
    // which a loaded machine may need before the step's end is recorded.
    let mut finished = runtime
        .hosted_validation(&checkout, &id(90), MAX_VALIDATION_WAIT_MS)
        .unwrap();
    for _ in 0..5 {
        if finished.state != HostedExecutionState::Running {
            break;
        }
        finished = runtime
            .hosted_validation(&checkout, &id(90), MAX_VALIDATION_WAIT_MS)
            .unwrap();
    }
    assert_eq!(finished.state, HostedExecutionState::Finished);
    let job = job_of(&id(90)).unwrap();
    assert_eq!(job.status, Status::Failed);
    let outcome = job.outcome.unwrap();
    assert_eq!(outcome.refs["exit_code"], "3");
    assert_eq!(outcome.refs["end"], "exited");
    // A cancelled step's Job reads cancelled; one Job per execution, however asked.
    std::fs::remove_file(root.join("go")).unwrap();
    runtime
        .hosted_validation_start(&checkout, start(91, held, 0), &mut tx)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while job_of(&id(91)).is_none_or(|job| job.status != Status::Running) {
        assert!(
            Instant::now() < deadline,
            "the second runner never showed a Job"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // HS2-WD475E: the same cancel again waits further until the runner confirms it.
    for _ in 0..5 {
        let stopped = runtime
            .hosted_validation_cancel(
                &checkout,
                HostedValidationCancel {
                    execution_id: id(91),
                    wait_ms: MAX_VALIDATION_WAIT_MS,
                },
                &mut tx,
            )
            .unwrap();
        if stopped.state != HostedExecutionState::Running {
            break;
        }
    }
    assert_eq!(job_of(&id(91)).unwrap().status, Status::Cancelled);
    let kinds: Vec<_> = store
        .list(&checkout)
        .unwrap()
        .jobs
        .iter()
        .filter(|job| job.kind.name == "validation-step")
        .map(|job| job.id.clone())
        .collect();
    assert_eq!(kinds.len(), 2);
}

#[test]
fn hs2_x6q8zj_a_dead_runner_is_lost_by_its_exact_journal_launch() {
    use hotsheet_jobs::{
        JobStore, ManualClock, Monitor, MonitorConfig, NoProbe, Status, StoreConfig, UlidSource,
    };
    use hotsheet_process_journal::ProcessJournal;
    let m = machine(10, false, unsupported);
    let runtime = m.runtime.clone().with_detached_validation();
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let checkout = m.target.id.clone();
    let store = JobStore::at(&m.home);
    let journal = ProcessJournal::at(&m.home);
    runtime
        .hosted_validation_start(&checkout, start(92, "--wait-file go", 0), &mut tx)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let (job, record) = loop {
        let jobs = store.list(&checkout).unwrap().jobs;
        if let Some(job) = jobs.into_iter().find(|job| {
            job.status == Status::Running
                && job
                    .external
                    .as_ref()
                    .is_some_and(|external| external.id == id(92))
        }) {
            let launch_id = job
                .lease
                .as_ref()
                .unwrap()
                .launch_id
                .as_ref()
                .expect("runner must carry its launch id");
            if let Some(record) = journal
                .list()
                .unwrap()
                .into_iter()
                .find(|record| &record.launch_id == launch_id)
            {
                break (job, record);
            }
        }
        assert!(
            Instant::now() < deadline,
            "runner Job and journal identity were not published"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        record.purpose,
        hotsheet_process_journal::Purpose::ValidationStep
    );
    assert_ne!(record.pid, std::process::id());
    // SAFETY: this is the live runner our parent just journaled, not a PID lookup.
    assert_eq!(
        unsafe { libc::kill(libc::pid_t::try_from(record.pid).unwrap(), libc::SIGKILL) },
        0
    );
    loop {
        if journal
            .list()
            .unwrap()
            .iter()
            .any(|entry| entry.launch_id == record.launch_id && entry.ended_ms.is_some())
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "parent did not record the runner exit"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // Collect the dead execution and stop any descendant the killed runner left.
    let _ = runtime
        .hosted_validation(&checkout, &id(92), MAX_VALIDATION_WAIT_MS)
        .unwrap();
    runtime.reap_orphaned_validations();
    let clock = Arc::new(ManualClock::at(job.lease.as_ref().unwrap().expires_ms));
    let expired = JobStore::with(&m.home, clock, Arc::new(UlidSource), StoreConfig::default());
    expired.reconcile(&checkout, &NoProbe).unwrap();
    assert_eq!(
        expired.get(&checkout, &job.id).unwrap().status,
        Status::Running,
        "lease-only recovery must still be inside its grace period"
    );
    let mut monitor = Monitor::new(
        expired.clone(),
        "synthetic-monitor",
        MonitorConfig::default(),
    )
    .with_process_journal(journal);
    monitor.tick().unwrap();
    assert_eq!(
        expired.get(&checkout, &job.id).unwrap().status,
        Status::Lost
    );
}

/// HS2-CS791H: a held step whose test is gone ends by itself. Its detached runner outlives
/// the test by design, and a test killed by its timeout removes nothing and drops no
/// machine, so the step must notice its owner's exit itself; a `sh` wait loop polled on
/// for hours once nothing would ever create its file.
#[test]
fn hs2_cs791h_a_held_step_ends_when_its_owning_test_exits() {
    let m = machine(10, false, unsupported);
    let runtime = m.runtime.clone().with_detached_validation();
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let checkout = m.target.id.clone();
    let registry = HostedValidationRegistry::new(&m.home);
    // The owner stands for a test process killed before it could clean up.
    let mut owner = hotsheet_ticketing::git::launch(fixture_program::path())
        .args(["--hold-ms", "60000"])
        .spawn()
        .unwrap();
    let mut step = start(93, "", 0);
    step.check = ValidationCheck::Command {
        program: fixture_program::path(),
        args: vec![
            "--run".into(),
            format!("--owner-pid {} --wait-file go --exit 0", owner.id()),
        ],
    };
    runtime
        .hosted_validation_start(&checkout, step, &mut tx)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let process = loop {
        let record = registry.record(&checkout, &id(93)).unwrap().unwrap();
        if let Some(process) = record
            .process
            .filter(|process| process.pid != process.host_pid)
        {
            break process;
        }
        assert!(
            Instant::now() < deadline,
            "the runner never launched the step: {record:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        runtime
            .hosted_validation(&checkout, &id(93), 300)
            .unwrap()
            .state,
        HostedExecutionState::Running,
        "it holds while its owner runs"
    );
    owner.kill().unwrap();
    owner.wait().unwrap();
    // HS2-WD475E: the same read again waits further on a loaded machine.
    let mut ended = runtime
        .hosted_validation(&checkout, &id(93), MAX_VALIDATION_WAIT_MS)
        .unwrap();
    for _ in 0..5 {
        if ended.state != HostedExecutionState::Running {
            break;
        }
        ended = runtime
            .hosted_validation(&checkout, &id(93), MAX_VALIDATION_WAIT_MS)
            .unwrap();
    }
    assert_eq!(ended.state, HostedExecutionState::Finished, "{ended:?}");
    let outcome = ended.outcome.unwrap();
    assert_eq!(outcome.end, ExecutionEnd::Exited);
    assert_eq!(outcome.exit_code, Some(125), "it gave up, unreleased");
    assert_eq!(process_started(process.pid), None, "the step still runs");
}
