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
