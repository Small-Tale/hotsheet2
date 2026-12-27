//! The disposable code origin uses a POSIX script for its local transport.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Stdio;

use hotsheet_model::{StartedPhase, Status};
use hotsheet_ticketing::claim_backends::{
    BackendConfiguration, BackendKind, Scope, git_store_sources,
};
use hotsheet_ticketing::claim_gate::attempt_id;
use hotsheet_ticketing::git::command_in;
use hotsheet_ticketing::gitref_cas::{GitRefCas, RefMarker, millis};
use hotsheet_ticketing::managed_completion::{CompletionError, CompletionStore};
use hotsheet_ticketing::{FsStore, ManagedCompletionMode, NewTicket, StoreMetadata, ops};

use super::super::*;

const REPOSITORY: &str = "example/fixture";
const CODE_ORIGIN: &str = "git@github.com:example/fixture.git";
const REPOSITORY_ID: u64 = 4912;
const BRANCH: &str = "refs/heads/main";
const CODE_OWNER_REF: &str = "refs/hotsheet/integration-owner";
const WORKER: &str = "synthetic-worker";

fn git_with_input(root: &Path, args: &[&str], input: &[u8]) -> String {
    let mut child = command_in(root)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn git(root: &Path, args: &[&str]) -> String {
    git_with_input(root, args, b"")
}

fn marker(root: &Path, value: Value, parents: &[&str]) -> String {
    let tree = git(root, &["mktree"]);
    let message = value.to_string();
    let mut args = vec!["commit-tree", &tree, "-m", &message];
    for parent in parents {
        args.extend(["-p", parent]);
    }
    git(root, &args)
}

fn path(path: &Path) -> &str {
    path.to_str().expect("synthetic path is UTF-8")
}

struct OperatorFixture {
    root: tempfile::TempDir,
    home: PathBuf,
    ticket_remote: PathBuf,
    args: ManagedCompletionArgs,
    code_head: String,
}

impl OperatorFixture {
    fn new() -> Self {
        assert!(
            std::env::var_os("GIT_SSH_COMMAND").is_none(),
            "ambient GIT_SSH_COMMAND would override the fixture's local-only transport"
        );
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let home = root.join("home");
        let ticket_remote = root.join("tickets.git");
        let code_remote = root.join("code.git");
        let code = root.join("code");
        let ticket_checkout = root.join("tickets");
        for repository in [&ticket_remote, &code_remote] {
            git(
                root,
                &["init", "-q", "--bare", "-b", "main", path(repository)],
            );
        }
        for checkout in [&code, &ticket_checkout] {
            git(root, &["init", "-q", "-b", "main", path(checkout)]);
            git(checkout, &["config", "user.name", "Fixture"]);
            git(
                checkout,
                &["config", "user.email", "fixture@example.invalid"],
            );
        }
        git(
            &ticket_checkout,
            &["remote", "add", "origin", path(&ticket_remote)],
        );
        git(&code, &["remote", "add", "origin", CODE_ORIGIN]);
        git(&code, &["config", "hotsheet.managedPublication", "true"]);
        // Keep the reviewed GitHub-shaped URL while routing its read transport
        // exclusively to this synthetic bare repository.
        let reader = root.join("read-fixture");
        std::fs::write(
            &reader,
            r#"#!/bin/sh
[ "$#" -eq 2 ] && [ "$1" = "git@github.com" ] &&
    [ "$2" = "git-upload-pack 'example/fixture.git'" ] || exit 1
exec git upload-pack "${0%/*}/code.git"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&reader, std::fs::Permissions::from_mode(0o700)).unwrap();
        git(
            &code,
            &["config", "core.sshCommand", &format!("'{}'", path(&reader))],
        );
        git(&code, &["config", "ssh.variant", "simple"]);

        let mut metadata = StoreMetadata::new("CL");
        metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
        let local = FsStore::init(&ticket_checkout, &metadata)
            .unwrap()
            .with_deferred_push();
        let ticket = Ulid::new();
        let now = now_ts();
        let expiry = now.plus_minutes(30);
        ops::create(
            &local,
            ticket,
            "CL",
            now.clone(),
            NewTicket {
                title: "Synthetic completion".into(),
                ..NewTicket::default()
            },
        )
        .unwrap();
        let claimed = ops::claim(&local, &ticket, &now, expiry.clone(), WORKER, None).unwrap();
        let claim_attempt = attempt_id(&claimed, WORKER).unwrap();
        ops::update(
            &local,
            &ticket,
            now.clone(),
            ops::TicketPatch {
                started_phase: Some(Some(StartedPhase::FinalTesting)),
                ..Default::default()
            },
        )
        .unwrap();
        let source_key = git_store_sources(&local).remove(0);
        Scope::Project {
            root: ticket_checkout.clone(),
        }
        .update(|registry| {
            registry
                .upsert_configuration(BackendConfiguration::new("fixture", BackendKind::GitRef)?)?;
            registry.bind_source(&source_key, "fixture");
            Ok(())
        })
        .unwrap();
        git(
            &ticket_checkout,
            &[
                "add",
                "--",
                hotsheet_ticketing::STORE_METADATA_FILE,
                hotsheet_ticketing::claim_backends::PROJECT_REGISTRY_FILE,
            ],
        );
        git(
            &ticket_checkout,
            &["commit", "-qm", "Configure synthetic Git-ref claims"],
        );
        git(&ticket_checkout, &["push", "-q", "origin", "HEAD:main"]);
        let cas = GitRefCas::new(&ticket_checkout, "origin");
        cas.acquire(
            &GitRefCas::ticket_ref(&ticket),
            RefMarker::new(
                WORKER,
                &claim_attempt.to_string(),
                millis(&now),
                millis(&expiry),
            ),
            millis(&now),
        )
        .unwrap();

        let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
            .register(&code, None, Some(CODE_ORIGIN.into()), vec![ticket_checkout])
            .unwrap();
        let qualified = ProjectTicketRef {
            project_id: checkout.id.clone(),
            connection_id: checkout.sources[0].connection_id.clone(),
            native_id: ticket.to_string(),
        };
        let owner = "11111111-2222-4333-8444-555555555555";
        let blob = git_with_input(&code, &["hash-object", "-w", "--stdin"], owner.as_bytes());
        git(
            &code,
            &["update-ref", "refs/hotsheet/local-integration-owner", &blob],
        );
        let acquisition_op = Ulid::new();
        let acquisition = marker(
            &code,
            json!({"version": 1, "owner": owner, "generation": "44444444-2222-4333-8444-555555555555", "publication": null}),
            &[],
        );
        git(
            &code,
            &[
                "update-ref",
                &format!("refs/hotsheet/local-completion-acquisitions/{acquisition_op}"),
                &acquisition,
            ],
        );
        let origin = GithubCodeOrigin::from_checkout(&checkout).unwrap();
        let acquisition = origin.prepared_acquisition(acquisition_op).unwrap();
        let ticket_authority = CompletionStore::new(&cas, BRANCH).unwrap();
        let pending = ticket_authority
            .prepare_paired_owner(&origin, REPOSITORY_ID, &acquisition, None)
            .unwrap();
        git(
            &code_remote,
            &[
                "fetch",
                "-q",
                path(&code),
                &format!("{}:{CODE_OWNER_REF}", acquisition.oid()),
            ],
        );
        ticket_authority
            .recover_paired_owner(&pending, acquisition_op, &origin, REPOSITORY_ID)
            .unwrap()
            .activate()
            .unwrap();

        let operation = Ulid::new();
        let code_head = marker(&code, json!({"fixture": "shipped code"}), &[]);
        let intent = marker(
            cas.repository(),
            json!({
                "version": 1, "operation": operation, "ticket": qualified.qualified(),
                "storeInstance": metadata.instance_id, "ticketBranch": BRANCH,
                "codeRepository": format!("github.com:{REPOSITORY_ID}"),
                "codeHead": code_head, "source": [&code_head]
            }),
            &[],
        );
        git(
            cas.repository(),
            &[
                "push",
                "-q",
                "origin",
                &format!("{intent}:refs/hotsheet/completion-intents/{operation}"),
            ],
        );
        let code_marker = marker(
            &code,
            json!({
                "version": 1, "owner": owner, "generation": "55555555-2222-4333-8444-555555555555",
                "publication": {"target": BRANCH, "head": code_head, "acquisition": acquisition.oid(),
                    "completionIntent": {"intent": intent, "operation": operation,
                        "ticket": qualified.qualified(), "source": [&code_head]}}
            }),
            &[acquisition.oid()],
        );
        git(
            &code_remote,
            &[
                "fetch",
                "-q",
                path(&code),
                &format!("{code_head}:{BRANCH}"),
                &format!("{code_marker}:{CODE_OWNER_REF}"),
            ],
        );
        Self {
            root: temporary,
            home,
            ticket_remote,
            args: ManagedCompletionArgs {
                ticket: qualified,
                ticket_branch: BRANCH.into(),
                operation,
                owner: acquisition.epoch(),
                repository_id: REPOSITORY_ID,
                code_marker,
                run_id: 42,
                run_attempt: 1,
                worker: WORKER.into(),
                claim_attempt,
                github_connection: Some("reviewed-source".into()),
                admitted: false,
            },
            code_head,
        }
    }

    fn run(&self, repository_id: u64) -> GithubRun {
        serde_json::from_value(json!({
            "id": 42, "run_attempt": 1, "name": "CI", "path": ".github/workflows/ci.yml",
            "event": "push", "status": "completed", "conclusion": "success",
            "head_branch": "main", "head_sha": self.code_head,
            "repository": { "id": repository_id, "full_name": REPOSITORY }
        }))
        .unwrap()
    }
}

#[test]
fn hs2_ydf0p6_native_operator_confirms_exact_ci_and_recovers_without_credentials() {
    let mut fixture = OperatorFixture::new();
    let actor = MutationActor::parse("human", Some("synthetic-operator".into())).unwrap();
    let base = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    let ticket = Ulid::from_string(&fixture.args.ticket.native_id).unwrap();
    let claim_ref = GitRefCas::ticket_ref(&ticket);
    let claim = git(&fixture.ticket_remote, &["rev-parse", &claim_ref]);
    let linked = std::mem::replace(&mut fixture.args.ticket.connection_id, "missing".into());
    assert!(
        execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
            panic!("a source outside the registered checkout must fail before provider access")
        })
        .is_err()
    );
    fixture.args.ticket.connection_id = linked;

    let intent = format!(
        "refs/hotsheet/completion-intents/{}",
        fixture.args.operation
    );
    let intent_oid = git(&fixture.ticket_remote, &["rev-parse", &intent]);
    git(
        &fixture.ticket_remote,
        &["update-ref", "-d", &intent, &intent_oid],
    );
    assert!(
        execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
            panic!("an operation without an immutable intent must fail before provider access")
        })
        .is_err()
    );
    git(
        &fixture.ticket_remote,
        &["update-ref", &intent, &intent_oid],
    );

    let attempt = std::mem::replace(&mut fixture.args.claim_attempt, Ulid::new());
    let stale = execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
        Ok(fixture.run(REPOSITORY_ID))
    })
    .unwrap_err();
    assert!(matches!(
        stale.downcast_ref::<SerialCompletionError>(),
        Some(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    fixture.args.claim_attempt = attempt;
    assert!(
        execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
            Ok(fixture.run(REPOSITORY_ID + 1))
        })
        .unwrap_err()
        .downcast_ref::<SerialCompletionError>()
        .is_some_and(|error| { matches!(error, SerialCompletionError::Evidence) })
    );
    assert_eq!(git(&fixture.ticket_remote, &["rev-parse", BRANCH]), base);
    assert_eq!(
        git(&fixture.ticket_remote, &["rev-parse", &claim_ref]),
        claim
    );

    let completed = execute(
        &fixture.args,
        &actor,
        &fixture.home,
        |checkout, selector, repo, run| {
            assert_eq!(checkout.id, fixture.args.ticket.project_id);
            assert_eq!((selector, repo, run), ("reviewed-source", REPOSITORY, 42));
            Ok(fixture.run(REPOSITORY_ID))
        },
    )
    .unwrap();
    let tip = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    assert_ne!(tip, base);
    assert!(matches!(&completed.cycle, ReceiptCycle::Current(_)));
    fixture.args.github_connection = None;
    let recovered = execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
        panic!("resuming a confirmed completion must not access the provider")
    })
    .unwrap();
    assert_eq!(completed, recovered);
    assert_eq!(git(&fixture.ticket_remote, &["rev-parse", BRANCH]), tip);

    let second = fixture.root.path().join("reopen");
    git(
        fixture.root.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            path(&fixture.ticket_remote),
            path(&second),
        ],
    );
    git(&second, &["config", "user.name", "Fixture"]);
    git(
        &second,
        &["config", "user.email", "fixture@example.invalid"],
    );
    let reopened = FsStore::open(&second).unwrap().with_deferred_push();
    ops::update(
        &reopened,
        &ticket,
        now_ts(),
        ops::TicketPatch {
            status: Some(Status::NotStarted),
            ..Default::default()
        },
    )
    .unwrap();
    git(&second, &["push", "-q", "origin", "HEAD:main"]);
    let reopened_tip = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    assert_ne!(tip, reopened_tip);
    let historical = execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
        panic!("resuming a historical receipt must not access the provider")
    })
    .unwrap();
    assert!(matches!(historical.cycle, ReceiptCycle::Historical(_)));
    assert_eq!(
        git(&fixture.ticket_remote, &["rev-parse", BRANCH]),
        reopened_tip
    );
}

/// HS2-H1CBM8: the worker admits the completion while its claim is live, releases, and the
/// handoff check finds the admission; the integrator then finalizes the admitted member
/// through `managed-complete --admitted` after the release, exactly once.
#[test]
fn hs2_h1cbm8_admitted_handoff_is_verified_then_finalized_by_the_integrator() {
    let mut fixture = OperatorFixture::new();
    let actor = MutationActor::parse("human", Some("synthetic-operator".into())).unwrap();
    let home = fixture.home.clone();
    let project = fixture.root.path().join("code");
    let tickets = fixture.root.path().join("tickets");
    let operation = fixture.args.operation;
    let attempt = fixture.args.claim_attempt;
    let selector = hotsheet_ticketing::TicketRef {
        connection_id: fixture.args.ticket.connection_id.clone(),
        native_id: fixture.args.ticket.native_id.clone(),
    };
    let ticket_ref = fixture.args.ticket.clone();
    let request = |action| ManagedAdmissionArgs {
        ticket: ticket_ref.clone(),
        ticket_branch: BRANCH.into(),
        operation,
        action,
    };
    let handoff = |attempt| {
        require_admitted_handoff_at(
            &home, &project, &selector, BRANCH, WORKER, attempt, operation,
        )
    };
    let missing = handoff(attempt).unwrap_err();
    assert!(
        missing.to_string().contains("managed-admission"),
        "{missing:#}"
    );

    let admitted = admission(
        &request(AdmissionAction::Admit {
            worker: WORKER.into(),
            claim_attempt: attempt,
        }),
        &home,
    )
    .unwrap();
    assert_eq!(admitted["operation"], json!(operation));

    // The worker releases; the keyed claim stays and the handoff check accepts it.
    let ticket = Ulid::from_string(&fixture.args.ticket.native_id).unwrap();
    let local = FsStore::open(&tickets).unwrap().with_deferred_push();
    ops::release(&local, &ticket, now_ts(), WORKER, false).unwrap();
    git(&tickets, &["push", "-q", "origin", "HEAD:main"]);
    handoff(attempt).unwrap();
    assert!(handoff(Ulid::new()).is_err());
    let shown = admission(
        &request(AdmissionAction::Show {
            worker: WORKER.into(),
            claim_attempt: attempt,
        }),
        &home,
    )
    .unwrap();
    assert_eq!(shown["admission"], admitted["admission"]);

    // The live-claim operator cannot take the released, admitted member.
    let base = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    assert!(
        execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
            Ok(fixture.run(REPOSITORY_ID))
        })
        .is_err()
    );
    assert_eq!(git(&fixture.ticket_remote, &["rev-parse", BRANCH]), base);

    fixture.args.admitted = true;
    let completed = execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
        Ok(fixture.run(REPOSITORY_ID))
    })
    .unwrap();
    assert!(matches!(&completed.cycle, ReceiptCycle::Current(_)));
    let tip = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    assert_ne!(tip, base);
    fixture.args.github_connection = None;
    let replay = execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
        panic!("a recorded receipt must not access the provider")
    })
    .unwrap();
    assert_eq!(replay, completed);
    assert_eq!(git(&fixture.ticket_remote, &["rev-parse", BRANCH]), tip);
    assert!(admission(&request(AdmissionAction::Abandon), &home).is_err());
}

/// The admitted handoff of the fixture's ticket in a fresh pool: the worker admits while
/// its claim is live, releases, and the pool records the handoff with its operation.
fn admitted_handoff_pool(
    fixture: &OperatorFixture,
) -> (hotsheet_cli::coordination::Coordinator, PathBuf, String) {
    admitted_pool(fixture, None)
}

/// [`admitted_handoff_pool`] whose integrator runs `strategy` (HS2-N0JAES batch members),
/// or registers with the default when `None`.
fn admitted_pool(
    fixture: &OperatorFixture,
    strategy: Option<hotsheet_cli::coordination::IntegrationStrategy>,
) -> (hotsheet_cli::coordination::Coordinator, PathBuf, String) {
    use hotsheet_cli::coordination::{
        Assignment, Coordinator, IntegrationStrategy, Phase, ReturnRoute, Role, StrategyRequest,
    };
    use hotsheet_ticketing::TicketRef;
    let home = fixture.home.clone();
    let project = fixture.root.path().join("code");
    let tickets = fixture.root.path().join("tickets");
    admission(
        &ManagedAdmissionArgs {
            ticket: fixture.args.ticket.clone(),
            ticket_branch: BRANCH.into(),
            operation: fixture.args.operation,
            action: AdmissionAction::Admit {
                worker: WORKER.into(),
                claim_attempt: fixture.args.claim_attempt,
            },
        },
        &home,
    )
    .unwrap();
    let ticket = Ulid::from_string(&fixture.args.ticket.native_id).unwrap();
    let local = FsStore::open(&tickets).unwrap().with_deferred_push();
    ops::release(&local, &ticket, now_ts(), WORKER, false).unwrap();
    git(&tickets, &["push", "-q", "origin", "HEAD:main"]);
    let slug = local.read_ticket(&ticket).unwrap().slug;

    let coordinator = Coordinator::open_with_registry_home(&project, &tickets, home).unwrap();
    let now = OffsetDateTime::now_utc().unix_timestamp();
    coordinator
        .register_with_strategy(
            Role::Integrator,
            "integrator",
            "generation-1",
            now,
            3600,
            ReturnRoute::HumanRelay,
            strategy.map_or_else(StrategyRequest::default, |requested| StrategyRequest {
                requested: Some(requested),
                default: IntegrationStrategy::Serial,
                all_participants_upgraded: true,
            }),
        )
        .unwrap();
    coordinator
        .register(
            Role::Worker,
            WORKER,
            "generation-1",
            now,
            3600,
            ReturnRoute::HumanRelay,
        )
        .unwrap();
    coordinator
        .assign(
            "integrator",
            "generation-1",
            now,
            Assignment {
                id: "member".into(),
                worker: WORKER.into(),
                generation: "generation-1".into(),
                ticket: TicketRef {
                    connection_id: fixture.args.ticket.connection_id.clone(),
                    native_id: fixture.args.ticket.native_id.clone(),
                },
                slug,
                base: fixture.code_head.clone(),
                phase: Phase::Offered,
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
            },
        )
        .unwrap();
    coordinator
        .worker_transition(WORKER, "generation-1", "member", Phase::Accepted, None)
        .unwrap();
    coordinator
        .worker_admitted_handoff(
            WORKER,
            "generation-1",
            "member",
            fixture.code_head.clone(),
            fixture.args.operation,
            true,
        )
        .unwrap();
    let note = Ulid::new();
    ops::add_note(
        &local,
        &ticket,
        note,
        now_ts(),
        hotsheet_model::NoteKind::Regular,
        format!(
            "## Review return\nmember {}\nSynthetic correction needed.",
            fixture.code_head
        ),
    )
    .unwrap();
    (coordinator, project, note.to_string())
}

fn remote_admission(remote: &Path, operation: Ulid) -> String {
    git(
        remote,
        &[
            "for-each-ref",
            "--format=%(refname)",
            &format!("refs/hotsheet/completion-admissions/{operation}"),
        ],
    )
}

/// HS2-K3D6CP: a review return retires the returned handoff's admission on the ticket
/// remote after the durable return. A refused return keeps it, an interrupted pair is
/// repaired by replaying the same return, and a further replay finds nothing to retire.
/// A second clone of the remote sees the admission gone and the claim marker unkeyed.
#[test]
fn hs2_k3d6cp_review_return_abandons_the_admission_and_a_replay_repairs_the_pair() {
    let fixture = OperatorFixture::new();
    let operation = fixture.args.operation;
    let (coordinator, project, note) = admitted_handoff_pool(&fixture);
    let home = fixture.home.clone();
    let abandon = || abandon_left_admission_at(&home, &coordinator, &project, "member", BRANCH);
    let ret = |evidence: &str| {
        coordinator.review_return(
            "integrator",
            "generation-1",
            OffsetDateTime::now_utc(),
            "member",
            evidence,
        )
    };
    let admitted = remote_admission(&fixture.ticket_remote, operation);
    assert!(!admitted.is_empty());
    let base = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    let ticket = Ulid::from_string(&fixture.args.ticket.native_id).unwrap();
    let claim_marker = |remote: &Path| {
        git(
            remote,
            &["log", "-1", "--format=%B", &GitRefCas::ticket_ref(&ticket)],
        )
    };
    // The released worker's marker is keyed to the admission until it is abandoned.
    assert!(claim_marker(&fixture.ticket_remote).contains(&operation.to_string()));

    // Still a handoff: nothing is given up, and a refused return changes nothing.
    assert_eq!(abandon().unwrap(), None);
    assert!(ret(&Ulid::new().to_string()).is_err());
    assert_eq!(abandon().unwrap(), None);
    assert_eq!(
        remote_admission(&fixture.ticket_remote, operation),
        admitted
    );

    // The return is recorded but the process stops before the remote half, or the
    // remote half cannot bind (an unregistered project): the admission stays and the
    // error says to repeat the command.
    ret(&note).unwrap();
    assert_eq!(
        remote_admission(&fixture.ticket_remote, operation),
        admitted
    );
    let unbound = abandon_left_admission_at(
        &home,
        &coordinator,
        &fixture.root.path().join("tickets"),
        "member",
        BRANCH,
    )
    .unwrap_err();
    assert!(
        format!("{unbound:#}").contains("repeat the same command"),
        "{unbound:#}"
    );
    assert_eq!(
        remote_admission(&fixture.ticket_remote, operation),
        admitted
    );

    // Replaying the same return repairs the pair, then finds nothing more to retire.
    ret(&note).unwrap();
    let report = abandon().unwrap().unwrap();
    assert_eq!(report["admission"], "abandoned");
    assert_eq!(report["completion_operation"], json!(operation));
    ret(&note).unwrap();
    assert_eq!(abandon().unwrap().unwrap()["admission"], "absent");

    // A second clone of the ticket remote sees the retired admission and an unkeyed
    // claim marker; the canonical branch never moved.
    let second = fixture.root.path().join("second-clone");
    git(
        fixture.root.path(),
        &[
            "clone",
            "-q",
            "--mirror",
            path(&fixture.ticket_remote),
            path(&second),
        ],
    );
    assert!(remote_admission(&second, operation).is_empty());
    let claim = claim_marker(&second);
    assert!(
        !claim.contains(&operation.to_string()),
        "the claim marker still names the operation: {claim}"
    );
    assert_eq!(git(&second, &["rev-parse", BRANCH]), base);
}

/// HS2-K3D6CP: an abandonment the operator already ran by hand leaves the review return's
/// remote half with nothing to do.
#[test]
fn hs2_k3d6cp_a_manual_abandonment_before_the_return_is_absent_afterwards() {
    let fixture = OperatorFixture::new();
    let operation = fixture.args.operation;
    let (coordinator, project, note) = admitted_handoff_pool(&fixture);
    let manual = ManagedAdmissionArgs {
        ticket: fixture.args.ticket.clone(),
        ticket_branch: BRANCH.into(),
        operation,
        action: AdmissionAction::Abandon,
    };
    admission(&manual, &fixture.home).unwrap();
    assert!(remote_admission(&fixture.ticket_remote, operation).is_empty());
    // The strict manual command still refuses a missing admission.
    assert!(admission(&manual, &fixture.home).is_err());
    coordinator
        .review_return(
            "integrator",
            "generation-1",
            OffsetDateTime::now_utc(),
            "member",
            &note,
        )
        .unwrap();
    let report = abandon_left_admission_at(&fixture.home, &coordinator, &project, "member", BRANCH)
        .unwrap()
        .unwrap();
    assert_eq!(report["admission"], "absent");
}

/// HS2-K3D6CP: once the admitted member has a receipt, the idempotent abandonment still
/// refuses, leaving the receipt and the canonical branch as they are.
#[test]
fn hs2_k3d6cp_a_finalized_admission_is_never_abandoned() {
    let mut fixture = OperatorFixture::new();
    let actor = MutationActor::parse("human", Some("synthetic-operator".into())).unwrap();
    let _pool = admitted_handoff_pool(&fixture);
    fixture.args.admitted = true;
    execute(&fixture.args, &actor, &fixture.home, |_, _, _, _| {
        Ok(fixture.run(REPOSITORY_ID))
    })
    .unwrap();
    let tip = git(&fixture.ticket_remote, &["rev-parse", BRANCH]);
    let checkout = reviewed_checkout(&fixture.home, &fixture.args.ticket).unwrap();
    let store = checkout
        .verified_git_source(&fixture.args.ticket.connection_id)
        .unwrap();
    let gate = ticket_gate_at(&fixture.home, &store).unwrap().unwrap();
    let serial = SerialCompletion::bind(&checkout, &fixture.args.ticket, &gate, BRANCH).unwrap();
    assert!(
        serial
            .abandon_admitted_if_present(fixture.args.operation)
            .is_err()
    );
    assert!(!remote_admission(&fixture.ticket_remote, fixture.args.operation).is_empty());
    assert_eq!(git(&fixture.ticket_remote, &["rev-parse", BRANCH]), tip);
}

/// HS2-N0JAES: batch completion replay across two hosts.
#[path = "managed_completion_batch_replay.rs"]
mod batch_replay;
