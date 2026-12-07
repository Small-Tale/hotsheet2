//! HS2-WDQZ37: a remote target's CI gate is watched on the machine that hosts the
//! target and followed over the reviewed transport with cursor replay. The hosted half
//! is a second runtime behind the real request dispatcher; its watch Job is judged in
//! its own Job store the way its monitor would. Synthetic data only.
use std::time::{Duration, Instant};

use hotsheet_jobs::JobStore;
use hotsheet_ticketing::orchestration::{
    AuditJournal, AuditOutcome, GateError, GateState, PlacementAction, TargetAction,
};
use hotsheet_ticketing::{NewTicket, ops};
use serde_json::json;

use super::gates::{Tick, judge, sha};
use super::tickets::{NOW, RemotePeer, machine, unsupported, worker};
use super::*;

pub(super) struct Remote {
    pub(super) peer: Arc<RemotePeer>,
    pub(super) runtime: OrchestrationRuntime,
    pub(super) owner: String,
    pub(super) run: String,
    _root: tempfile::TempDir,
}

impl Remote {
    pub(super) fn calls(&self, needle: &str) -> Vec<(String, String)> {
        self.peer
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(_, path)| path.contains(needle))
            .cloned()
            .collect()
    }
    pub(super) fn answer_with(&self, status: Option<u16>) {
        *self
            .peer
            .status_override
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = status;
    }
    fn host_jobs(&self) -> Vec<hotsheet_jobs::Job> {
        JobStore::at(&self.peer.hosted.home)
            .list(&self.peer.hosted.target.id)
            .unwrap()
            .jobs
    }
    fn own_jobs(&self) -> usize {
        // The orchestrating machine's Job store, under the checkout the gate belongs to.
        JobStore::at(&self.runtime.home)
            .list(&self.owner)
            .unwrap()
            .jobs
            .len()
    }
}

/// An orchestrating machine with a run on a target another machine hosts.
pub(super) fn remote(tx: &mut Transaction<'_>) -> Remote {
    let peer = Arc::new(RemotePeer {
        hosted: machine(99, false, unsupported),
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
    let runtime = OrchestrationRuntime::new(
        home,
        checkouts,
        ProviderConfigRegistry::new(root.path().join("providers.json")),
        secrets.clone(),
        peer.clone(),
        id(10),
    )
    .unwrap();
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
                    expected_repository_identity: Some(
                        "https://github.com/example/widgets.git".into(),
                    ),
                    site_of: None,
                }],
            },
            tx,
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
            tx,
        )
        .unwrap();
    allow_on(
        &runtime,
        &target.owner_checkout_id,
        &target.target_id,
        &[TargetAction::WorkStart],
        &[],
        tx,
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
    let work = ops::create(
        &peer.hosted.target_store,
        ulid::Ulid::new(),
        "TGT",
        NOW.into(),
        NewTicket {
            title: "Remote work".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let run = runtime
        .run_dispatch(
            &owner.id,
            serde_json::from_value(json!({
                "ticket": {"native_id": orchestration.slug},
                "target_id": id(1), "connection_id": peer.hosted.target_connection(),
                "native_id": work.id.to_string(), "operation_id": "op-1",
                "worker_id": "remote-worker",
            }))
            .unwrap(),
            Some(&worker()),
            tx,
        )
        .unwrap()
        .run
        .run_id;
    Remote {
        peer,
        runtime,
        owner: owner.id,
        run,
        _root: root,
    }
}

/// Give a hosted checkout a Git remote.
pub(super) fn git_remote(root: &Path, url: &str) {
    for args in [&["init", "-q"][..], &["remote", "add", "origin", url][..]] {
        let status = hotsheet_ticketing::git::command_in(root)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success());
    }
}

fn link(r: &Remote, commit: &str, tx: &mut Transaction<'_>) -> GateView {
    r.runtime
        .gate_link(
            &r.owner,
            &r.run,
            serde_json::from_value(json!({"commit": commit})).unwrap(),
            Some(&worker()),
            tx,
        )
        .unwrap()
}

pub(super) fn sync(r: &Remote, wait_ms: u64, tx: &mut Transaction<'_>) -> RunGates {
    r.runtime
        .gate_sync(
            &r.owner,
            &r.run,
            &SyncGates { wait_ms },
            Some(&worker()),
            tx,
        )
        .unwrap()
}

#[test]
fn hs2_jgat4h_obstructed_audit_writes_report_codes_without_changing_decisions() {
    let mut rng = Rng(119);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let r = remote(&mut tx);
    let blocking_path = |home: &Path, owner: &str| {
        let journal = AuditJournal::new(home, owner).unwrap();
        std::fs::create_dir_all(journal.directory()).unwrap();
        let path = journal.directory().join(format!("{owner}.jsonl"));
        std::fs::create_dir(&path).unwrap();
        path
    };
    let host_checkout = &r.peer.hosted.target.id;
    let host_audit = blocking_path(&r.peer.hosted.home, host_checkout);
    let trace = tempfile::NamedTempFile::new().unwrap();
    let writer = trace.reopen().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.try_clone().unwrap())
        .finish();
    let outcome = super::super::scheduler::DecisionOutcome {
        action: PlacementAction::Start,
        target_id: id(1),
        session_id: None,
        step_id: None,
        outcome: "synthetic_decision_detail".into(),
        detail: None,
        operation_id: "synthetic-operation".into(),
        run_id: None,
    };

    tracing::subscriber::with_default(subscriber, || {
        let refused = r.runtime.gate_link(
            &r.owner,
            &r.run,
            serde_json::from_value(json!({"commit": sha('a')})).unwrap(),
            Some(&worker()),
            &mut tx,
        );
        assert!(matches!(
            refused,
            Err(OrchestrationError::Gate(GateError::RepositoryMismatch))
        ));
        assert!(r.host_jobs().is_empty());
        std::fs::remove_dir(host_audit).unwrap();

        let scheduler = fixture();
        let own_journal = AuditJournal::new(&scheduler.home, &scheduler.owner.id).unwrap();
        let own_audit = blocking_path(&scheduler.home, &scheduler.owner.id);
        let record_scheduler = || {
            scheduler.runtime.scheduler_audit(
                &scheduler.owner.id,
                "scheduler_start",
                &outcome,
                true,
                None,
                tx.clock.now_ms(),
            );
        };
        record_scheduler();
        std::fs::remove_dir(own_audit).unwrap();
        record_scheduler();
        let audit = own_journal.read(0, 100).unwrap();
        assert_eq!(
            audit
                .entries
                .iter()
                .filter(|entry| entry.record.action == "scheduler_start"
                    && entry.record.outcome == AuditOutcome::Succeeded)
                .count(),
            1
        );
    });

    let trace = std::fs::read_to_string(trace.path()).unwrap();
    let warnings = trace
        .lines()
        .filter(|line| line.contains("orchestration audit entry not written"))
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].contains("hosted_gate_watch") && warnings[0].contains(host_checkout));
    assert!(
        warnings[1].contains("scheduler_start")
            && warnings[1].contains("synthetic-operation")
            && warnings[1].contains(&outcome.target_id)
    );
    let mut failures = warnings.iter().map(|line| {
        line.split_once("failures=")
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    });
    assert!(failures.next().unwrap() < failures.next().unwrap());
    assert!(warnings.iter().all(|line| line.contains("invalid_request")
        && !line.contains("synthetic_decision_detail")
        && !line.contains("widgets")
        && !line.contains(r.peer.hosted.home.to_str().unwrap())));
}

#[test]
fn hs2_wdqz37_a_remote_targets_ci_gate_is_watched_on_its_host_and_followed_by_cursor() {
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let r = remote(&mut tx);
    let (a, b) = (sha('a'), sha('b'));
    let host_checkout = r.peer.hosted.target.id.clone();

    // HS2-K2YE6A: the host watches only a repository its own checkout names. Before
    // the hosted checkout has that remote, the link is refused by the gate's own code,
    // the host records the refusal and starts nothing.
    let refused = r.runtime.gate_link(
        &r.owner,
        &r.run,
        serde_json::from_value(json!({"commit": a})).unwrap(),
        Some(&worker()),
        &mut tx,
    );
    assert!(matches!(
        refused,
        Err(OrchestrationError::Gate(GateError::RepositoryMismatch))
    ));
    assert!(r.host_jobs().is_empty());
    let audit =
        hotsheet_ticketing::orchestration::AuditJournal::new(&r.peer.hosted.home, &host_checkout)
            .unwrap()
            .read(0, 50)
            .unwrap();
    assert!(audit.entries.iter().any(|entry| {
        entry.record.action == "hosted_gate_watch"
            && entry.record.outcome == hotsheet_ticketing::orchestration::AuditOutcome::Denied
            && entry.record.reason.as_deref() == Some("gate_repository_mismatch")
    }));
    git_remote(
        Path::new(&r.peer.hosted.target.root),
        "git@github.com:Example/widgets.git",
    );

    // Linking starts the watch on the hosting machine, with its credentials: the Job
    // lives in the host's store and the orchestrating machine keeps none.
    let linked = link(&r, &a, &mut tx);
    assert_eq!(linked.gate.state, GateState::Pending);
    let starts = r.calls("/target-gates");
    assert_eq!(starts.len(), 2, "the refused start, then this one");
    assert!(starts.iter().all(|(method, _)| method == "POST"));
    let jobs = r.host_jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(linked.gate.watch_ref.as_deref(), Some(jobs[0].id.as_str()));
    assert!(
        jobs[0].ticket.is_none(),
        "nothing on the host is tied to a ticket"
    );
    assert_eq!(r.own_jobs(), 0);
    // Linking again starts nothing new there.
    link(&r, &a, &mut tx);
    assert_eq!(r.host_jobs().len(), 1);

    // The host's monitor judges the run green while a sync waits on the host's long
    // poll: the wait ends on that change, not on a timer.
    let (home, job) = (r.peer.hosted.home.clone(), jobs[0].id.clone());
    let (checkout, commit) = (host_checkout.clone(), a.clone());
    let judged = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        judge(&home, &checkout, &job, "green", &commit, 61);
    });
    let started = Instant::now();
    let mut green = sync(&r, 15_000, &mut tx);
    while green.summary.ci == GateState::Pending {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the verdict never ended a wait"
        );
        green = sync(&r, 15_000, &mut tx);
    }
    judged.join().unwrap();
    assert_eq!(green.summary.ci, GateState::Passed);
    let evidence = green.summary.gates[0].evidence.clone().unwrap();
    assert_eq!(
        (evidence.reference.as_str(), evidence.commit.as_str()),
        ("61", a.as_str())
    );
    let waits: Vec<String> = r
        .calls("/target-gates?")
        .into_iter()
        .map(|(_, path)| path)
        .filter(|path| path.contains("&after="))
        .collect();
    assert!(
        waits.iter().any(|path| path.contains("wait_ms=8000")),
        "the wait is the host's long poll: {waits:?}"
    );
    assert_eq!(r.own_jobs(), 0);

    // Cursor replay: an older cursor is answered at once; the current one waits.
    let watch = HostedGateWatch {
        commit: a.clone(),
        repository: "example/widgets".into(),
        workflow: "CI".into(),
        branch: "main".into(),
        artifact: None,
        provider: None,
        again: false,
    };
    let hosted = &r.peer.hosted.runtime;
    let asked = Instant::now();
    let replayed = hosted
        .hosted_gate(&host_checkout, &watch, Some(0), MAX_HOSTED_GATE_WAIT_MS)
        .unwrap();
    assert!(asked.elapsed() < Duration::from_secs(2));
    assert_eq!(replayed.state, GateState::Passed);
    let asked = Instant::now();
    let unchanged = hosted
        .hosted_gate(&host_checkout, &watch, Some(replayed.cursor), 300)
        .unwrap();
    assert!(asked.elapsed() >= Duration::from_millis(250));
    assert_eq!(unchanged.cursor, replayed.cursor);
    assert!(matches!(
        hosted.hosted_gate(&host_checkout, &watch, None, MAX_HOSTED_GATE_WAIT_MS + 1),
        Err(OrchestrationError::Invalid(_))
    ));

    // An older peer without the route: this machine's adapter watches, as before.
    r.answer_with(Some(404));
    let fallback = link(&r, &b, &mut tx);
    assert_eq!(fallback.gate.state, GateState::Pending);
    assert_eq!(r.own_jobs(), 1);
    // The peer is upgraded: the next sync asks it, finds it does not watch the gate
    // yet, and has it watch there.
    r.answer_with(None);
    let healed = sync(&r, 0, &mut tx);
    assert_eq!(healed.summary.ci, GateState::Pending);
    let hosted_b = r
        .host_jobs()
        .into_iter()
        .find(|job| job.id != jobs[0].id)
        .expect("the host watches the commit now");
    assert_eq!(
        r.runtime
            .gate(&r.owner, &fallback.gate.gate_id)
            .unwrap()
            .watch_ref
            .as_deref(),
        Some(hosted_b.id.as_str())
    );

    // A peer that fails leaves the gate as it stands, and a sync does not fail.
    r.answer_with(Some(500));
    let failing = sync(&r, 0, &mut tx);
    assert_eq!(failing.summary.ci, GateState::Pending);
    assert!(failing.changed.is_empty());
    // The follower backs off instead of asking again at once.
    let mut follow = GateFollowState::default();
    let before = r.calls("/target-gates").len();
    let asked = Instant::now();
    let step = r
        .runtime
        .gate_follow_step(&r.owner, &mut follow, 600, &mut tx);
    assert!(step.active && step.changed.is_empty());
    assert!(asked.elapsed() >= Duration::from_millis(400));
    let asked_host = r.calls("/target-gates").len() - before;
    assert!(
        (1..=2).contains(&asked_host),
        "the host was asked, and not again at once: {asked_host}"
    );
    r.answer_with(None);

    // The follower long-polls the host and records its red verdict.
    let mut follow = GateFollowState::default();
    let (home, job, checkout, commit) = (
        r.peer.hosted.home.clone(),
        hosted_b.id.clone(),
        host_checkout.clone(),
        b.clone(),
    );
    let judged = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        judge(&home, &checkout, &job, "red", &commit, 62);
    });
    let started = Instant::now();
    loop {
        let step = r
            .runtime
            .gate_follow_step(&r.owner, &mut follow, 15_000, &mut tx);
        if !step.changed.is_empty() {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the follower never saw the verdict"
        );
    }
    judged.join().unwrap();
    let red = r.runtime.gate(&r.owner, &fallback.gate.gate_id).unwrap();
    assert_eq!(red.state, GateState::Failed);
    assert_eq!(red.evidence.unwrap().reference, "62");
    // Nothing is left to follow.
    assert!(
        !r.runtime
            .gate_follow_step(&r.owner, &mut follow, 0, &mut tx)
            .active
    );
}

/// HS2-1P1HJT: a follower that first meets the hosting machine while it is offline
/// leaves the gate pending, and asks again at its next step instead of keeping that
/// denial for ten minutes: once the host is back, the verdict it reached meanwhile is
/// recorded once.
#[test]
fn hs2_1p1hjt_a_follower_meeting_an_offline_host_asks_again_at_its_next_step() {
    let tick = Tick(std::sync::atomic::AtomicU64::new(200));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &tick,
        rng: &mut rng,
    };
    let r = remote(&mut tx);
    git_remote(
        Path::new(&r.peer.hosted.target.root),
        "https://github.com/example/widgets.git",
    );
    let a = sha('a');
    let linked = link(&r, &a, &mut tx);
    assert_eq!(linked.gate.state, GateState::Pending);
    let job = linked.gate.watch_ref.clone().unwrap();
    // The host goes offline before any follower confirmed its authority.
    r.peer.offline.store(true, Ordering::SeqCst);
    let mut follow = GateFollowState::default();
    for _ in 0..2 {
        let step = r
            .runtime
            .gate_follow_step(&r.owner, &mut follow, 0, &mut tx);
        assert!(step.active && step.changed.is_empty());
        tick.0.fetch_add(1, Ordering::SeqCst);
    }
    let waiting = r.runtime.gate(&r.owner, &linked.gate.gate_id).unwrap();
    assert_eq!(
        (waiting.state, waiting.evidence.is_none()),
        (GateState::Pending, true)
    );
    // Meanwhile the host's watch passes; the host is back a moment later.
    judge(
        &r.peer.hosted.home,
        &r.peer.hosted.target.id,
        &job,
        "green",
        &a,
        81,
    );
    r.peer.offline.store(false, Ordering::SeqCst);
    let step = r
        .runtime
        .gate_follow_step(&r.owner, &mut follow, 0, &mut tx);
    assert_eq!(step.changed, vec![linked.gate.gate_id.clone()]);
    let passed = r.runtime.gate(&r.owner, &linked.gate.gate_id).unwrap();
    assert_eq!(passed.state, GateState::Passed);
    assert_eq!(passed.evidence.unwrap().reference, "81");
    assert_eq!(
        passed
            .history
            .iter()
            .filter(|entry| entry.to == GateState::Passed)
            .count(),
        1
    );
    assert!(
        !r.runtime
            .gate_follow_step(&r.owner, &mut follow, 0, &mut tx)
            .active
    );
}

#[test]
fn hs2_2222qp_a_remote_targets_gitlab_gate_is_watched_on_its_host() {
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let r = remote(&mut tx);
    let a = sha('a');
    let host_checkout = r.peer.hosted.target.id.clone();
    let gitlab = |project: &str, tx: &mut Transaction<'_>| {
        r.runtime.gate_link(
            &r.owner,
            &r.run,
            serde_json::from_value(json!({"commit": a, "provider": "gitlab-ci",
                "repository": project}))
            .unwrap(),
            Some(&worker()),
            tx,
        )
    };
    // The host's checkout names a nested GitLab project; another project is refused
    // there before anything starts (HS2-K2YE6A).
    git_remote(
        Path::new(&r.peer.hosted.target.root),
        "git@gitlab.example.test:Acme/Platform/Widgets.git",
    );
    assert!(matches!(
        gitlab("acme/other", &mut tx),
        Err(OrchestrationError::Gate(GateError::RepositoryMismatch))
    ));
    assert!(r.host_jobs().is_empty());
    // The project it names is watched on the host, with the host's credentials.
    let linked = gitlab("acme/platform/widgets", &mut tx).unwrap();
    assert_eq!(linked.gate.provider, "gitlab-ci");
    let jobs = r.host_jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].kind.name, "gitlab-ci");
    assert_eq!(
        r.own_jobs(),
        0,
        "nothing is watched on the orchestrating machine"
    );
    let posts = r.calls("/target-gates");
    assert!(posts.iter().all(|(method, _)| method == "POST"));
    // The host's monitor judges it green; the orchestrator reads it from the host.
    judge(
        &r.peer.hosted.home,
        &host_checkout,
        &jobs[0].id,
        "green",
        &a,
        41,
    );
    sync(&r, 0, &mut tx);
    // The refused link stands as its own (unwatched) gate; this one is green.
    let green = r.runtime.gate(&r.owner, &linked.gate.gate_id).unwrap();
    assert_eq!(green.state, GateState::Passed, "{green:?}");
    let evidence = green.evidence.unwrap();
    assert_eq!(
        (evidence.provider.as_str(), evidence.reference.as_str()),
        ("gitlab-ci", "41")
    );
    assert!(
        r.calls("/target-gates?")
            .iter()
            .any(|(_, path)| path.contains("&provider=gitlab-ci")),
        "the hosted read names the provider"
    );
}

#[test]
fn hs2_56mtyn_a_remote_targets_circleci_gate_passes_the_check_through_the_repository_it_names() {
    let mut rng = Rng(101);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let r = remote(&mut tx);
    let a = sha('a');
    let circleci = |slug: &str, tx: &mut Transaction<'_>| {
        r.runtime.gate_link(
            &r.owner,
            &r.run,
            serde_json::from_value(json!({"commit": a, "provider": "circleci",
                "repository": slug}))
            .unwrap(),
            Some(&worker()),
            tx,
        )
    };
    git_remote(
        Path::new(&r.peer.hosted.target.root),
        "git@github.com:Acme/Widgets.git",
    );
    // Another repository and the same path on another host are refused on the host
    // before anything starts. HS2-YA5S82: a slug that names no repository is not yet
    // known there, never a mismatch.
    assert!(matches!(
        circleci("circleci/0b1c2d3e/4f5a6b7c", &mut tx),
        Err(OrchestrationError::Gate(GateError::RepositoryUnknown))
    ));
    for refused in ["gh/acme/other", "bb/acme/widgets"] {
        assert!(
            matches!(
                circleci(refused, &mut tx),
                Err(OrchestrationError::Gate(GateError::RepositoryMismatch))
            ),
            "{refused}"
        );
    }
    assert!(r.host_jobs().is_empty());
    // The slug naming the checkout's GitHub repository is watched on the host.
    let linked = circleci("gh/acme/widgets", &mut tx).unwrap();
    assert_eq!(linked.gate.provider, "circleci");
    let jobs = r.host_jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].kind.name, "circleci");
    assert_eq!(r.own_jobs(), 0);
    // The long form of the slug names the same repository; as another slug it is its
    // own watch.
    circleci("github/acme/widgets", &mut tx).unwrap();
    assert_eq!(r.host_jobs().len(), 2);
}

/// HS2-YA5S82: a Buildkite pipeline or a CircleCI `circleci/<org-id>/<project-id>` slug
/// names no repository. The host answers a retryable `gate_repository_unknown` (503)
/// and records that it wants the pipeline's repository, without a provider call and
/// without starting anything; once its Job monitor has recorded the repository (played
/// here through the monitor's own record), the watch is checked against the
/// checkout's remotes by host and path: the same repository passes, another
/// repository, the same path on another host, or a pipeline the monitor could not read
/// is refused as a mismatch. Repeats, interleaving and a moved pipeline are covered.
#[test]
fn hs2_ya5s82_a_hosted_pipeline_slug_passes_once_the_hosts_monitor_read_its_repository() {
    use hotsheet_jobs::{BUILDKITE_KIND, CIRCLECI_KIND, PipelineRepositories};
    let mut rng = Rng(103);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let r = remote(&mut tx);
    let a = sha('a');
    let link = |provider: &str, slug: &str, tx: &mut Transaction<'_>| {
        r.runtime.gate_link(
            &r.owner,
            &r.run,
            serde_json::from_value(json!({"commit": a, "provider": provider,
                "repository": slug}))
            .unwrap(),
            Some(&worker()),
            tx,
        )
    };
    git_remote(
        Path::new(&r.peer.hosted.target.root),
        "git@github.com:Acme/Widgets.git",
    );
    let host = PipelineRepositories::at(&r.peer.hosted.home);
    // The host answers on its own (wall) clock, as its monitor records.
    let record = |provider: &str, slug: &str, url: Option<&str>| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        host.record(provider, slug, url, u64::try_from(now).unwrap())
            .unwrap();
    };
    let unknown = |result: Result<GateView, OrchestrationError>| match result {
        Err(error @ OrchestrationError::Gate(GateError::RepositoryUnknown)) => {
            assert_eq!(error_status(&error), 503);
            assert_eq!(error.code(), "gate_repository_unknown");
        }
        other => panic!("expected gate_repository_unknown, got {other:?}"),
    };
    let mismatch = |result: Result<GateView, OrchestrationError>| {
        assert!(
            matches!(
                result,
                Err(OrchestrationError::Gate(GateError::RepositoryMismatch))
            ),
            "{result:?}"
        );
    };
    // Not known yet, asked twice: retryable, one want recorded, nothing started.
    for _ in 0..2 {
        unknown(link(BUILDKITE_KIND, "acme/widgets-ci", &mut tx));
    }
    unknown(link(CIRCLECI_KIND, "circleci/0b1c2d3e/4f5a6b7c", &mut tx));
    assert_eq!(
        host.wanted(),
        vec![
            (BUILDKITE_KIND.to_owned(), "acme/widgets-ci".to_owned()),
            (
                CIRCLECI_KIND.to_owned(),
                "circleci/0b1c2d3e/4f5a6b7c".to_owned()
            ),
        ]
    );
    assert!(r.host_jobs().is_empty());
    // The monitor reads the other pipelines first: refused as mismatches.
    for (slug, url) in [
        ("acme/other-ci", Some("git@github.com:acme/other.git")),
        (
            "acme/gitlab-ci",
            Some("https://gitlab.com/acme/widgets.git"),
        ),
        ("acme/private-ci", None),
    ] {
        unknown(link(BUILDKITE_KIND, slug, &mut tx));
        record(BUILDKITE_KIND, slug, url);
        mismatch(link(BUILDKITE_KIND, slug, &mut tx));
    }
    assert!(r.host_jobs().is_empty());
    // The pipeline that builds the checkout's repository (any URL spelling, any case)
    // passes and is watched on the host; repeating the link finds the same watch.
    record(
        BUILDKITE_KIND,
        "acme/widgets-ci",
        Some("https://github.com/acme/widgets"),
    );
    let linked = link(BUILDKITE_KIND, "acme/widgets-ci", &mut tx).unwrap();
    assert_eq!(linked.gate.provider, BUILDKITE_KIND);
    assert_eq!(r.host_jobs().len(), 1);
    link(BUILDKITE_KIND, "acme/widgets-ci", &mut tx).unwrap();
    assert_eq!(r.host_jobs().len(), 1);
    record(
        CIRCLECI_KIND,
        "circleci/0b1c2d3e/4f5a6b7c",
        Some("git@github.com:acme/widgets.git"),
    );
    link(CIRCLECI_KIND, "circleci/0b1c2d3e/4f5a6b7c", &mut tx).unwrap();
    assert_eq!(r.host_jobs().len(), 2);
    assert!(host.wanted().is_empty());
    // A pipeline moved to another repository is refused from then on.
    record(
        BUILDKITE_KIND,
        "acme/widgets-ci",
        Some("https://github.com/acme/elsewhere"),
    );
    mismatch(link(BUILDKITE_KIND, "acme/widgets-ci", &mut tx));
    assert_eq!(r.own_jobs(), 0);
}
