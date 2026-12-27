//! HS2-N0JAES: batch completion replay across two hosts against bare code and ticket remotes.
//!
//! Host A is the fixture's code checkout, ticket clone and home, which hold the paired owner
//! identity and the coordination pool. Host B has its own home, checkout registry and fresh
//! clones of both remotes. Without a fresh-clone ledger rebuild (HS2-Z24GMK), host B carries
//! host A's `batches.json` as a copy; everything else it reads from the remotes. Synthetic
//! data only.

use std::collections::BTreeMap;

use hotsheet_cli::coordination::batch::{BatchConclusion, BatchFailure, BatchLedger, LEDGER_FILE};
use hotsheet_cli::coordination::batch_replay::{
    MemberCompletion, ReceiptFacts, check_staging_tip, replay_completions,
};
use hotsheet_cli::coordination::batch_staged::StagingOpen;
use hotsheet_cli::coordination::strategy::CircuitBreaker;
use hotsheet_cli::coordination::{Coordinator, IntegrationStrategy, Phase};
use hotsheet_ticketing::TicketRef;

use super::*;

const INTEGRATOR: &str = "integrator";
const GENERATION: &str = "generation-1";
const MEMBER: &str = "member";
const STAGING_BRANCH: &str = "integration";
const LIMITS: CircuitBreaker = CircuitBreaker {
    max_red_batches: 5,
    max_red_minutes: 600,
};
const TICKET_OWNER_REF: &str = "refs/hotsheet/completion-owner";
const RECEIPTS: &str = "refs/hotsheet/completion-receipts/";
const RESERVATIONS: &str = "refs/hotsheet/completion-reservations/";

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

/// Every ref of a bare remote with its object, for exact before/after comparisons.
fn refs(remote: &Path) -> BTreeMap<String, String> {
    git(
        remote,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    )
    .lines()
    .filter_map(|line| line.split_once(' '))
    .map(|(name, oid)| (name.to_owned(), oid.to_owned()))
    .collect()
}

fn count(remote: &Path, prefix: &str) -> usize {
    refs(remote)
        .keys()
        .filter(|r| r.starts_with(prefix))
        .count()
}

/// The remote could not confirm the step: nothing after it was written.
fn unconfirmed(error: anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<SerialCompletionError>(),
        Some(SerialCompletionError::Completion(
            CompletionError::RemoteUnconfirmed
        ))
    )
}

/// The publication or owner evidence this host can see does not authorize the step.
fn evidence(error: anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<SerialCompletionError>(),
        Some(SerialCompletionError::Evidence)
    )
}

fn code_remote(f: &OperatorFixture) -> PathBuf {
    f.root.path().join("code.git")
}

/// A synthetic outage of one bare remote: its directory is unreadable until the outage
/// ends, so every fetch, listing and push to it fails. Dropping it restores access.
struct Outage {
    remote: PathBuf,
}

impl Outage {
    fn begin(remote: &Path) -> Self {
        std::fs::set_permissions(remote, std::fs::Permissions::from_mode(0o000)).unwrap();
        Self {
            remote: remote.to_owned(),
        }
    }

    fn end(self) {}
}

impl Drop for Outage {
    fn drop(&mut self) {
        // A panic here would abort an already failing test; report and let it unwind.
        if let Err(error) =
            std::fs::set_permissions(&self.remote, std::fs::Permissions::from_mode(0o755))
        {
            eprintln!("cannot restore the synthetic remote after its outage: {error}");
        }
    }
}

/// The ticket remote accepts everything except a completion receipt, so finalization
/// stops after its reservation as if the link dropped before the last push.
fn refuse_receipts(remote: &Path) -> PathBuf {
    let hook = remote.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        "#!/bin/sh\nwhile read -r old new ref; do\n    case \"$ref\" in\n        refs/hotsheet/completion-receipts/*) echo 'synthetic outage' >&2; exit 1 ;;\n    esac\ndone\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o700)).unwrap();
    hook
}

fn args_for(
    f: &OperatorFixture,
    ticket: &ProjectTicketRef,
    provider: bool,
) -> ManagedCompletionArgs {
    ManagedCompletionArgs {
        ticket: ticket.clone(),
        ticket_branch: BRANCH.into(),
        operation: f.args.operation,
        owner: f.args.owner,
        repository_id: REPOSITORY_ID,
        code_marker: f.args.code_marker.clone(),
        run_id: f.args.run_id,
        run_attempt: f.args.run_attempt,
        worker: WORKER.into(),
        claim_attempt: f.args.claim_attempt,
        github_connection: provider.then(|| "reviewed-source".into()),
        admitted: true,
    }
}

/// A second host: its own home and checkout registry, and fresh clones of both remotes.
struct Host {
    home: PathBuf,
    code: PathBuf,
    tickets: PathBuf,
    ticket: ProjectTicketRef,
}

impl Host {
    fn join(f: &OperatorFixture, name: &str) -> Self {
        let root = f.root.path();
        let base = root.join(name);
        let home = base.join("home");
        let code = base.join("code");
        let tickets = base.join("tickets");
        git(
            root,
            &[
                "clone",
                "-q",
                "--no-local",
                path(&f.ticket_remote),
                path(&tickets),
            ],
        );
        git(root, &["init", "-q", "-b", "main", path(&code)]);
        for checkout in [&code, &tickets] {
            git(checkout, &["config", "user.name", "Fixture"]);
            git(
                checkout,
                &["config", "user.email", "fixture@example.invalid"],
            );
        }
        git(&code, &["remote", "add", "origin", CODE_ORIGIN]);
        git(&code, &["config", "hotsheet.managedPublication", "true"]);
        let reader = root.join("read-fixture");
        git(
            &code,
            &["config", "core.sshCommand", &format!("'{}'", path(&reader))],
        );
        git(&code, &["config", "ssh.variant", "simple"]);
        git(&code, &["fetch", "-q", "origin"]);
        let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
            .register(&code, None, Some(CODE_ORIGIN.into()), vec![tickets.clone()])
            .unwrap();
        assert_ne!(checkout.id, f.args.ticket.project_id);
        let ticket = ProjectTicketRef {
            project_id: checkout.id.clone(),
            connection_id: checkout.sources[0].connection_id.clone(),
            native_id: f.args.ticket.native_id.clone(),
        };
        Self {
            home,
            code,
            tickets,
            ticket,
        }
    }

    /// Carry host A's ledger file, the only local state current code can move (HS2-Z24GMK).
    fn carry_ledger(&self, from: &Path) -> BatchLedger {
        let bytes = std::fs::read(from.join(".git/hotsheet-coordination").join(LEDGER_FILE))
            .expect("host A keeps a batch ledger");
        let carried = self.home.join(LEDGER_FILE);
        std::fs::write(&carried, &bytes).unwrap();
        serde_json::from_slice(&std::fs::read(carried).unwrap()).unwrap()
    }

    fn store(&self) -> GitRefCas {
        GitRefCas::new(&self.tickets, "origin")
    }

    /// The receipt this host can read back for the fixture's operation, without any
    /// provider access, as replay facts.
    fn receipt(&self, f: &OperatorFixture, actor: &MutationActor) -> Option<ReceiptFacts> {
        let cas = self.store();
        let store = CompletionStore::new(&cas, BRANCH).unwrap();
        store.receipt(f.args.operation).unwrap()?;
        let recovered = execute(
            &args_for(f, &self.ticket, false),
            actor,
            &self.home,
            |_, _, _, _| panic!("reading a recorded receipt must not access the provider"),
        )
        .unwrap();
        Some(ReceiptFacts {
            operation: recovered.publication.operation.to_string(),
            ticket: recovered.publication.ticket.to_string(),
            publication: recovered.publication.code_head,
        })
    }

    fn ticket_status(&self, f: &OperatorFixture) -> Status {
        git(
            &self.tickets,
            &["pull", "-q", "--ff-only", "origin", "main"],
        );
        let ticket = Ulid::from_string(&f.args.ticket.native_id).unwrap();
        FsStore::open(&self.tickets)
            .unwrap()
            .read_ticket(&ticket)
            .unwrap()
            .status
    }
}

fn replay(ledger: &BatchLedger, facts: Option<ReceiptFacts>) -> Vec<(String, MemberCompletion)> {
    replay_completions(ledger, |operation| {
        facts.clone().filter(|facts| facts.operation == operation)
    })
    .into_iter()
    .map(|r| (r.batch, r.completion))
    .collect()
}

fn members() -> Vec<(String, Vec<String>)> {
    vec![(MEMBER.into(), vec!["src/member.rs".into()])]
}

fn shipping(commit: &str) -> BTreeMap<String, Vec<String>> {
    BTreeMap::from([(MEMBER.to_owned(), vec![commit.to_owned()])])
}

/// An unstaged batch of the admitted member, pushed as the fixture's published code head
/// and green on its covering run.
fn green_batch(f: &OperatorFixture) -> Coordinator {
    let (coordinator, _, _) = admitted_pool(f, Some(IntegrationStrategy::Batch));
    let at = now();
    coordinator
        .batch_open(INTEGRATOR, GENERATION, at, "b1", members(), LIMITS)
        .unwrap();
    coordinator
        .batch_pushed(
            INTEGRATOR,
            GENERATION,
            at,
            "b1",
            &f.code_head,
            shipping(&f.code_head),
            vec!["smoke".into()],
        )
        .unwrap();
    coordinator
        .batch_result(
            INTEGRATOR,
            GENERATION,
            at,
            "b1",
            "run-42",
            BatchConclusion::Success,
            LIMITS,
        )
        .unwrap();
    coordinator
}

fn phase(coordinator: &Coordinator) -> Phase {
    coordinator.state().unwrap().assignments[MEMBER].phase
}

/// Host B's own code acquisition, prepared on top of the current code owner marker.
fn prepare_acquisition(host: &Host) -> (Ulid, String) {
    git(&host.code, &["fetch", "-q", "origin", CODE_OWNER_REF]);
    let predecessor = git(&host.code, &["rev-parse", "FETCH_HEAD"]);
    let owner = "77777777-2222-4333-8444-555555555555";
    let blob = git_with_input(
        &host.code,
        &["hash-object", "-w", "--stdin"],
        owner.as_bytes(),
    );
    git(
        &host.code,
        &["update-ref", "refs/hotsheet/local-integration-owner", &blob],
    );
    let operation = Ulid::new();
    let acquisition = marker(
        &host.code,
        json!({"version": 1, "owner": owner, "generation": "66666666-2222-4333-8444-555555555555", "publication": null}),
        &[&predecessor],
    );
    git(
        &host.code,
        &[
            "update-ref",
            &format!("refs/hotsheet/local-completion-acquisitions/{operation}"),
            &acquisition,
        ],
    );
    (operation, acquisition)
}

/// The owner moves hosts in the middle of a batch: host A's finalization stops after its
/// reservation, host B can neither finish it nor take ownership while it is reserved, host
/// A finishes from the retained reservation, and host B then takes ownership. Every replay
/// from either host returns the one receipt, and no code is pushed again.
#[test]
fn hs2_n0jaes_an_owner_move_waits_for_the_interrupted_member_and_replays_it_once() {
    let fixture = OperatorFixture::new();
    let actor = MutationActor::parse("human", Some("synthetic-operator".into())).unwrap();
    let coordinator = green_batch(&fixture);
    assert_eq!(phase(&coordinator), Phase::Ci);
    let code = code_remote(&fixture);
    let published = refs(&code);
    let base = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    let host_a = args_for(&fixture, &fixture.args.ticket, true);

    // The ticket remote drops the receipt push: only the reservation exists.
    let hook = refuse_receipts(&fixture.ticket_remote);
    assert!(
        execute(&host_a, &actor, &fixture.home, |_, _, _, _| {
            Ok(fixture.run(REPOSITORY_ID))
        })
        .is_err_and(unconfirmed)
    );
    assert_eq!(count(&fixture.ticket_remote, RESERVATIONS), 1);
    assert_eq!(count(&fixture.ticket_remote, RECEIPTS), 0);
    assert_eq!(git(&fixture.ticket_remote, &["rev-parse", BRANCH]), base);
    let reserved = refs(&fixture.ticket_remote);

    // Host B has the remotes and a carried ledger, but not the owner identity.
    let host_b = Host::join(&fixture, "host-b");
    let ledger = host_b.carry_ledger(&fixture.root.path().join("code"));
    assert_eq!(
        replay(&ledger, host_b.receipt(&fixture, &actor)),
        [("b1".into(), MemberCompletion::Pending)]
    );
    std::fs::remove_file(hook).unwrap();
    assert!(
        execute(
            &args_for(&fixture, &host_b.ticket, true),
            &actor,
            &host_b.home,
            |_, _, _, _| Ok(fixture.run(REPOSITORY_ID)),
        )
        .is_err_and(evidence),
        "a host without the paired owner identity must not finish another owner's reservation"
    );
    assert_eq!(refs(&fixture.ticket_remote), reserved);
    let (acquisition_op, acquisition) = prepare_acquisition(&host_b);
    let origin_b = GithubCodeOrigin::from_checkout(
        &CheckoutRegistry::new(host_b.home.join("checkouts.json"))
            .describe(&host_b.ticket.project_id)
            .unwrap(),
    )
    .unwrap();
    let prepared = origin_b.prepared_acquisition(acquisition_op).unwrap();
    let cas_b = host_b.store();
    let store_b = CompletionStore::new(&cas_b, BRANCH).unwrap();
    let reserved_owner = reserved[TICKET_OWNER_REF].clone();
    assert!(matches!(
        store_b.prepare_paired_owner(&origin_b, REPOSITORY_ID, &prepared, Some(&reserved_owner)),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerBusy
        ))
    ));
    assert_eq!(refs(&fixture.ticket_remote), reserved);
    assert_eq!(phase(&coordinator), Phase::Ci);

    // Host A reconnects and finishes from the retained reservation without reading CI.
    let recovery_a = args_for(&fixture, &fixture.args.ticket, false);
    let completed = execute(&recovery_a, &actor, &fixture.home, |_, _, _, _| {
        panic!("a retained reservation finishes without the provider")
    })
    .unwrap();
    assert!(matches!(&completed.cycle, ReceiptCycle::Current(_)));
    let tip = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    assert_ne!(tip, base);

    // Now Ready, the owner moves to host B through the code acquisition.
    let ready = git(&fixture.ticket_remote, &["rev-parse", TICKET_OWNER_REF]);
    let pending = store_b
        .prepare_paired_owner(&origin_b, REPOSITORY_ID, &prepared, Some(&ready))
        .unwrap();
    git(
        &code,
        &[
            "fetch",
            "-q",
            path(&host_b.code),
            &format!("{acquisition}:{CODE_OWNER_REF}"),
        ],
    );
    store_b
        .recover_paired_owner(&pending, acquisition_op, &origin_b, REPOSITORY_ID)
        .unwrap()
        .activate()
        .unwrap();

    // Replays from both hosts return the one receipt; nothing is pushed again.
    let settled = refs(&fixture.ticket_remote);
    for (ticket, home, provider) in [
        (&host_b.ticket, &host_b.home, false),
        (&fixture.args.ticket, &fixture.home, false),
        (&fixture.args.ticket, &fixture.home, true),
    ] {
        let args = args_for(&fixture, ticket, provider);
        let replayed = execute(&args, &actor, home, |_, _, _, _| {
            panic!("a recorded receipt must not access the provider")
        })
        .unwrap();
        assert_eq!(replayed, completed);
    }
    assert_eq!(refs(&fixture.ticket_remote), settled);
    assert_eq!(count(&fixture.ticket_remote, RECEIPTS), 1);
    let mut moved = published.clone();
    moved.insert(CODE_OWNER_REF.into(), acquisition);
    assert_eq!(
        refs(&code),
        moved,
        "only the owner acquisition changed code refs"
    );
    assert_eq!(refs(&code)[BRANCH], fixture.code_head);

    assert_eq!(
        replay(&ledger, host_b.receipt(&fixture, &actor)),
        [(
            "b1".into(),
            MemberCompletion::Completed {
                publication: fixture.code_head.clone()
            }
        )]
    );
    assert_eq!(host_b.ticket_status(&fixture), Status::Completed);
}

/// A denied staged promotion: the staged batch goes red and main never receives its
/// commit, so finalization writes nothing and the member stays open with its admission.
/// The re-staged batch is promoted, the member completes once, and replay attributes the
/// completion to the batch that took it again (the superseded-member fix).
#[test]
fn hs2_n0jaes_a_denied_staged_promotion_leaves_the_member_open_until_its_restage_lands() {
    let fixture = OperatorFixture::new();
    let actor = MutationActor::parse("human", Some("synthetic-operator".into())).unwrap();
    let code = code_remote(&fixture);
    // Staged: the published head sits on the integration branch, main on its base.
    let base_main = marker(&code, json!({"fixture": "main before promotion"}), &[]);
    git(
        &code,
        &[
            "update-ref",
            &format!("refs/heads/{STAGING_BRANCH}"),
            &fixture.code_head,
        ],
    );
    git(&code, &["update-ref", BRANCH, &base_main]);
    let (coordinator, project, _) = admitted_pool(&fixture, Some(IntegrationStrategy::CiStaged));
    let at = now();
    let staging = || StagingOpen {
        branch: STAGING_BRANCH.into(),
        main_commit: base_main.clone(),
    };
    let stage = |batch: &str| {
        coordinator
            .batch_open_staged(
                INTEGRATOR,
                GENERATION,
                at,
                batch,
                members(),
                LIMITS,
                staging(),
            )
            .unwrap();
        coordinator
            .batch_staged(
                INTEGRATOR,
                GENERATION,
                at,
                batch,
                &fixture.code_head,
                shipping(&fixture.code_head),
                vec!["smoke".into()],
            )
            .unwrap();
    };
    stage("s1");
    coordinator
        .batch_result(
            INTEGRATOR,
            GENERATION,
            at,
            "s1",
            "run-41",
            BatchConclusion::Failure,
            LIMITS,
        )
        .unwrap();
    // Promotion is denied, and main never receives the staged commit.
    assert!(
        coordinator
            .batch_promote(INTEGRATOR, GENERATION, at, "s1", &fixture.code_head)
            .is_err()
    );
    let before = refs(&fixture.ticket_remote);
    assert!(
        execute(
            &args_for(&fixture, &fixture.args.ticket, true),
            &actor,
            &fixture.home,
            |_, _, _, _| Ok(fixture.run(REPOSITORY_ID)),
        )
        .is_err_and(evidence),
        "a member whose code never reached main must not complete"
    );
    assert_eq!(refs(&fixture.ticket_remote), before);
    assert!(!remote_admission(&fixture.ticket_remote, fixture.args.operation).is_empty());
    let host_b = Host::join(&fixture, "host-b");
    assert_eq!(
        replay(
            &host_b.carry_ledger(&project),
            host_b.receipt(&fixture, &actor)
        ),
        [("s1".into(), MemberCompletion::Pending)]
    );
    assert_eq!(host_b.ticket_status(&fixture), Status::Started);

    // The red batch is attributed and re-staged; the member keeps its admission.
    coordinator
        .batch_follow_ups(
            INTEGRATOR,
            GENERATION,
            at,
            "s1",
            vec![BatchFailure {
                key: "synthetic-check".into(),
                follow_up: "HS2-SYNTHETIC".into(),
                follow_up_ticket: Some(TicketRef {
                    connection_id: fixture.args.ticket.connection_id.clone(),
                    native_id: Ulid::new().to_string(),
                }),
                suspects: Vec::new(),
            }],
        )
        .unwrap();
    coordinator
        .batch_restage(
            INTEGRATOR,
            GENERATION,
            at,
            "s1",
            "red staged run",
            Vec::new(),
        )
        .unwrap();
    assert_eq!(phase(&coordinator), Phase::Handoff);
    stage("s2");
    coordinator
        .batch_result(
            INTEGRATOR,
            GENERATION,
            at,
            "s2",
            "run-42",
            BatchConclusion::Success,
            LIMITS,
        )
        .unwrap();
    // scripts/push.sh --promote fast-forwards main to the exact green staged SHA.
    git(&code, &["update-ref", BRANCH, &fixture.code_head]);
    coordinator
        .batch_promote(INTEGRATOR, GENERATION, at, "s2", &fixture.code_head)
        .unwrap();
    let promoted = refs(&code);
    let args = args_for(&fixture, &fixture.args.ticket, true);
    let completed = execute(&args, &actor, &fixture.home, |_, _, _, _| {
        Ok(fixture.run(REPOSITORY_ID))
    })
    .unwrap();
    let settled = refs(&fixture.ticket_remote);
    assert_eq!(
        execute(&args, &actor, &fixture.home, |_, _, _, _| {
            panic!("a recorded receipt must not access the provider")
        })
        .unwrap(),
        completed
    );
    assert_eq!(refs(&fixture.ticket_remote), settled);
    assert_eq!(count(&fixture.ticket_remote, RECEIPTS), 1);
    assert_eq!(refs(&code), promoted);

    let host_c = Host::join(&fixture, "host-c");
    assert_eq!(
        replay(
            &host_c.carry_ledger(&project),
            host_c.receipt(&fixture, &actor)
        ),
        [
            (
                "s1".into(),
                MemberCompletion::Superseded { by: "s2".into() }
            ),
            (
                "s2".into(),
                MemberCompletion::Completed {
                    publication: fixture.code_head.clone()
                }
            ),
        ]
    );
    assert_eq!(host_c.ticket_status(&fixture), Status::Completed);
}

/// The code remote is unreachable before the reservation, the ticket remote drops the
/// receipt after it, and the code remote is unreachable again during the retry. Each
/// failure leaves no receipt and no partial ticket change; the reconnected retry
/// completes once, and the code remote is never pushed to.
#[test]
fn hs2_n0jaes_disconnected_remotes_during_finalization_complete_exactly_once() {
    let fixture = OperatorFixture::new();
    let actor = MutationActor::parse("human", Some("synthetic-operator".into())).unwrap();
    let _coordinator = green_batch(&fixture);
    let code = code_remote(&fixture);
    let published = refs(&code);
    let admitted = refs(&fixture.ticket_remote);
    let args = args_for(&fixture, &fixture.args.ticket, true);
    let attempt = || {
        execute(&args, &actor, &fixture.home, |_, _, _, _| {
            Ok(fixture.run(REPOSITORY_ID))
        })
    };

    // The ticket remote is unreachable: nothing is read or written.
    let outage = Outage::begin(&fixture.ticket_remote);
    assert!(attempt().is_err_and(unconfirmed));
    outage.end();
    assert_eq!(refs(&fixture.ticket_remote), admitted);

    // The code remote is unreachable: the publication cannot be verified, so nothing is
    // reserved.
    let outage = Outage::begin(&code);
    assert!(attempt().is_err_and(unconfirmed));
    outage.end();
    assert_eq!(refs(&fixture.ticket_remote), admitted);

    // The receipt push is dropped after the reservation.
    let hook = refuse_receipts(&fixture.ticket_remote);
    assert!(attempt().is_err_and(unconfirmed));
    assert_eq!(count(&fixture.ticket_remote, RESERVATIONS), 1);
    assert_eq!(count(&fixture.ticket_remote, RECEIPTS), 0);
    std::fs::remove_file(hook).unwrap();
    let reserved = refs(&fixture.ticket_remote);

    // The retry needs the code owner's view, and the code remote is gone again.
    let outage = Outage::begin(&code);
    assert!(attempt().is_err_and(unconfirmed));
    outage.end();
    assert_eq!(refs(&fixture.ticket_remote), reserved);

    let completed = attempt().unwrap();
    let settled = refs(&fixture.ticket_remote);
    assert_eq!(attempt().unwrap(), completed);
    assert_eq!(refs(&fixture.ticket_remote), settled);
    assert_eq!(count(&fixture.ticket_remote, RECEIPTS), 1);
    assert_eq!(refs(&code), published, "finalization never pushes code");

    let host_b = Host::join(&fixture, "host-b");
    assert_eq!(
        replay(
            &host_b.carry_ledger(&fixture.root.path().join("code")),
            host_b.receipt(&fixture, &actor)
        ),
        [(
            "b1".into(),
            MemberCompletion::Completed {
                publication: fixture.code_head.clone()
            }
        )]
    );
}

/// Another clone rebuilds the staging branch after host B copied the ledger. Host B reads
/// the integration tip from the bare code remote and refuses to act on its stale batch;
/// the batch's own staged commit or a batch stacked on it is accepted. The finalization
/// wiring that calls this check belongs to HS2-133KP1.
#[test]
fn hs2_n0jaes_a_second_host_refuses_a_stale_staging_tip_from_the_code_remote() {
    let fixture = OperatorFixture::new();
    let code = code_remote(&fixture);
    let base_main = marker(&code, json!({"fixture": "main before promotion"}), &[]);
    let staged_ref = format!("refs/heads/{STAGING_BRANCH}");
    git(&code, &["update-ref", &staged_ref, &fixture.code_head]);
    git(&code, &["update-ref", BRANCH, &base_main]);
    let (coordinator, project, _) = admitted_pool(&fixture, Some(IntegrationStrategy::CiStaged));
    let at = now();
    coordinator
        .batch_open_staged(
            INTEGRATOR,
            GENERATION,
            at,
            "s1",
            members(),
            LIMITS,
            StagingOpen {
                branch: STAGING_BRANCH.into(),
                main_commit: base_main.clone(),
            },
        )
        .unwrap();
    coordinator
        .batch_staged(
            INTEGRATOR,
            GENERATION,
            at,
            "s1",
            &fixture.code_head,
            shipping(&fixture.code_head),
            vec!["smoke".into()],
        )
        .unwrap();
    let host_b = Host::join(&fixture, "host-b");
    let ledger = host_b.carry_ledger(&project);
    let tip = |host: &Host| {
        git(&host.code, &["ls-remote", "origin", &staged_ref])
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(check_staging_tip(&ledger, "s1", &tip(&host_b)), Ok(()));

    // A third clone rebuilds the staging branch on main without this batch.
    let host_c = Host::join(&fixture, "host-c");
    let rebuilt = marker(&host_c.code, json!({"fixture": "rebuilt staging tip"}), &[]);
    git(
        &host_c.code,
        &[
            "push",
            "-q",
            path(&code),
            &format!("+{rebuilt}:{staged_ref}"),
        ],
    );
    let stale = tip(&host_b);
    assert_eq!(stale, rebuilt);
    let refused = check_staging_tip(&ledger, "s1", &stale).unwrap_err();
    assert!(refused.contains("stale staging tip"), "{refused}");
    // Nothing on the ticket remote or the member moved.
    assert_eq!(count(&fixture.ticket_remote, RECEIPTS), 0);
    assert_eq!(count(&fixture.ticket_remote, RESERVATIONS), 0);
    assert_eq!(
        coordinator.state().unwrap().assignments[MEMBER].phase,
        Phase::Ci
    );
}
