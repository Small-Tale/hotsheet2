//! Disposable two-remote receivers for commissioning (HS2-K4NXF9). The pre-receive
//! hooks follow the HS2-M3MK0J receiving fixtures: test-owned policy that logs each
//! received ref set, so the operation under test cannot choose its own role.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;
use crate::StoreMetadata;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = run(command_in(dir)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args))
    .unwrap_or_else(|error| panic!("git {args:?}: {error}"));
    output.stdout_lossy().trim().to_owned()
}

fn executable(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

/// What a receiving remote refuses.
#[derive(Clone, Copy)]
enum Policy {
    /// No receiver policy: Git applies every transaction it can.
    Open,
    /// Refuse every ref set an unmanaged writer sends.
    RefuseAll,
    /// Refuse only the authority refs; branches stay open.
    RefuseAuthorityOnly,
}

struct Remotes {
    _root: tempfile::TempDir,
    root: PathBuf,
    code_remote: PathBuf,
    ticket_remote: PathBuf,
    code: PathBuf,
    store: PathBuf,
}

impl Remotes {
    fn new(code: Policy, ticket: Policy) -> Self {
        Self::build(code, ticket, false)
    }

    /// With `integration`, the code remote also has the pilot's integration branch.
    fn build(code: Policy, ticket: Policy, integration: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let code_remote = root.join("code.git");
        let ticket_remote = root.join("ticket.git");
        for remote in [&code_remote, &ticket_remote] {
            git(
                &root,
                &[
                    "init",
                    "-q",
                    "--bare",
                    "-b",
                    "main",
                    remote.to_str().unwrap(),
                ],
            );
        }
        let code_clone = root.join("code");
        git(
            &root,
            &["init", "-q", "-b", "main", code_clone.to_str().unwrap()],
        );
        fs::create_dir_all(code_clone.join(".githooks")).unwrap();
        let guard = code_clone.join(".githooks/pre-push");
        fs::write(&guard, "#!/bin/sh\nexit 0\n").unwrap();
        executable(&guard);
        git(&code_clone, &["add", ".githooks/pre-push"]);
        git(&code_clone, &["commit", "-q", "-m", "Track the guard"]);
        git(&code_clone, &["config", "core.hooksPath", ".githooks"]);
        git(
            &code_clone,
            &["remote", "add", "origin", code_remote.to_str().unwrap()],
        );
        git(&code_clone, &["push", "-q", "origin", "main"]);
        if integration {
            git(&code_clone, &["push", "-q", "origin", "main:integration"]);
        }
        let store = root.join("store");
        FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
        git(&store, &["add", "--all"]);
        git(
            &store,
            &["commit", "-q", "--allow-empty", "-m", "Establish the store"],
        );
        git(
            &store,
            &["remote", "add", "origin", ticket_remote.to_str().unwrap()],
        );
        git(&store, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
        let remotes = Self {
            _root: dir,
            root,
            code_remote,
            ticket_remote,
            code: code_clone,
            store,
        };
        remotes.install(&remotes.code_remote, code);
        remotes.install(&remotes.ticket_remote, ticket);
        remotes
    }

    fn install(&self, remote: &Path, policy: Policy) {
        let hooks = remote.join("hooks");
        fs::write(hooks.join("received-refs"), "").unwrap();
        let pattern = match policy {
            Policy::Open => return,
            Policy::RefuseAll => "*",
            Policy::RefuseAuthorityOnly => "refs/hotsheet/*",
        };
        let hook = hooks.join("pre-receive");
        fs::write(
            &hook,
            format!(
                r#"#!/bin/sh
set -eu
refs=$(awk '{{print $3}}' | LC_ALL=C sort | paste -s -d ',' -)
printf '%s\n' "$refs" >> hooks/received-refs
for ref in $(printf '%s' "$refs" | tr ',' ' '); do
  case "$ref" in {pattern}) echo "unmanaged writer refused: $ref" >&2; exit 1;; esac
done
"#
            ),
        )
        .unwrap();
        executable(&hook);
    }

    fn target(&self) -> CommissionTarget {
        CommissionTarget {
            code_root: self.code.clone(),
            store_root: self.store.clone(),
            ticket_branch: "refs/heads/main".to_owned(),
            code_probe_url: None,
            ticket_probe_url: None,
        }
    }

    fn snapshot(&self) -> (String, String) {
        let refs = |remote: &Path| {
            git(
                remote,
                &["for-each-ref", "--format=%(refname) %(objectname)"],
            )
        };
        (refs(&self.code_remote), refs(&self.ticket_remote))
    }

    fn received(remote: &Path) -> Vec<String> {
        fs::read_to_string(remote.join("hooks/received-refs"))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

fn status<'a>(report: &'a CommissionReport, side: Side, id: &str) -> &'a Check {
    report
        .checks
        .iter()
        .find(|check| check.side == side && check.id == id)
        .unwrap_or_else(|| panic!("no {side:?} {id} check in {report:#?}"))
}

fn protection(report: &CommissionReport) -> Vec<(Side, String, CheckStatus)> {
    report
        .checks
        .iter()
        .filter(|check| check.id.starts_with("protects:"))
        .map(|check| (check.side, check.id.clone(), check.status))
        .collect()
}

fn family(prefix: &str) -> String {
    format!("protects:{prefix}{PROBE_CONFLICT}")
}

fn expected_protection(status: impl Fn(&str) -> CheckStatus) -> Vec<(Side, String, CheckStatus)> {
    let mut expected = Vec::new();
    for reference in [CODE_OWNER_REF, CODE_BRANCHES[0]] {
        let id = format!("protects:{reference}");
        expected.push((Side::Code, id.clone(), status(&id)));
    }
    let mut ticket = vec![format!("protects:{TICKET_OWNER_REF}")];
    ticket.extend(TICKET_REF_FAMILIES.iter().map(|prefix| family(prefix)));
    ticket.push("protects:refs/heads/main".to_owned());
    for id in ticket {
        expected.push((Side::Ticket, id.clone(), status(&id)));
    }
    expected
}

/// Run `enable` on an unready fixture and return how many checks did not pass.
fn refused(remotes: &Remotes) -> usize {
    let report = enable(&remotes.target()).unwrap();
    assert!(!report.ready && !report.changed);
    report
        .checks
        .iter()
        .filter(|check| check.status != CheckStatus::Passed)
        .count()
}

fn opted_in(remotes: &Remotes) -> (bool, bool) {
    (
        code_opted_in(&remotes.code),
        ticket_opted_in(&remotes.store),
    )
}

#[test]
fn hs2_k4nxf9_readiness_passes_and_protection_stays_unverified_without_probing() {
    let remotes = Remotes::new(Policy::RefuseAll, Policy::RefuseAll);
    let before = remotes.snapshot();
    let report = check(&remotes.target(), false).unwrap();
    for (side, id) in [
        (Side::Code, "history"),
        (Side::Code, "origin"),
        (Side::Code, "hooks"),
        (Side::Code, "atomic-push"),
        (Side::Ticket, "history"),
        (Side::Ticket, "origin"),
        (Side::Ticket, "canonical-branch"),
        (Side::Ticket, "atomic-push"),
    ] {
        assert_eq!(
            status(&report, side, id).status,
            CheckStatus::Passed,
            "{id}"
        );
    }
    assert_eq!(
        protection(&report),
        expected_protection(|_| CheckStatus::Unverified)
    );
    assert!(!report.ready && !report.probed && !report.changed);
    assert!(report.next_steps[0].contains("Rerun with --probe"));
    assert!(Remotes::received(&remotes.code_remote).is_empty());
    assert!(Remotes::received(&remotes.ticket_remote).is_empty());
    assert_eq!(remotes.snapshot(), before);
    assert_eq!(opted_in(&remotes), (false, false));
}

#[test]
fn hs2_k4nxf9_open_receivers_stay_unverified_unchanged_and_unenabled() {
    let remotes = Remotes::new(Policy::Open, Policy::Open);
    let before = remotes.snapshot();
    let report = check(&remotes.target(), true).unwrap();
    assert_eq!(
        protection(&report),
        expected_protection(|_| CheckStatus::Unverified)
    );
    let branch = status(&report, Side::Ticket, "protects:refs/heads/main");
    assert_eq!(
        branch.detail,
        "the receiver applied no policy to an unmanaged update"
    );
    assert!(
        branch
            .next_step
            .as_deref()
            .unwrap()
            .contains("allow only the trusted managed writer")
    );
    assert_eq!(remotes.snapshot(), before);
    assert_eq!(refused(&remotes), 8);
    assert_eq!(remotes.snapshot(), before);
    assert_eq!(opted_in(&remotes), (false, false));
}

#[test]
fn hs2_k4nxf9_protecting_receivers_commission_once_and_rerun_idempotently() {
    // An integration branch on the code remote joins the fenced set.
    let remotes = Remotes::build(Policy::RefuseAll, Policy::RefuseAll, true);
    let mut target = remotes.target();
    target.code_probe_url = Some(format!("file://{}", remotes.code_remote.display()));
    let before = remotes.snapshot();
    let store_head = git(&remotes.store, &["rev-parse", "HEAD"]);
    let report = enable(&target).unwrap();
    assert!(report.ready && report.probed && report.changed);
    assert!(report.next_steps.is_empty());
    let mut expected = expected_protection(|_| CheckStatus::Passed);
    expected.insert(
        2,
        (
            Side::Code,
            "protects:refs/heads/integration".to_owned(),
            CheckStatus::Passed,
        ),
    );
    assert_eq!(protection(&report), expected);
    assert!(
        status(&report, Side::Code, "protects:refs/heads/main")
            .detail
            .contains("pre-receive hook declined")
    );
    assert_eq!(remotes.snapshot(), before);
    let claims = format!("refs/hotsheet/claims/{PROBE_CONFLICT}");
    assert!(
        Remotes::received(&remotes.ticket_remote)
            .contains(&format!("{claims},{claims}/{PROBE_CONFLICT}"))
    );
    assert_eq!(Remotes::received(&remotes.code_remote).len(), 3);
    assert_eq!(opted_in(&remotes), (true, true));
    assert_eq!(
        git(&remotes.store, &["log", "-1", "--format=%s"]),
        "Commission managed completion"
    );
    assert_eq!(git(&remotes.store, &["rev-parse", "HEAD~1"]), store_head);

    let committed = git(&remotes.store, &["rev-parse", "HEAD"]);
    let rerun = enable(&target).unwrap();
    assert!(rerun.ready && !rerun.changed);
    assert_eq!(git(&remotes.store, &["rev-parse", "HEAD"]), committed);
    assert_eq!(opted_in(&remotes), (true, true));
    assert_eq!(remotes.snapshot(), before);
}

#[test]
fn hs2_k4nxf9_partial_protection_names_each_open_branch() {
    let remotes = Remotes::new(Policy::RefuseAuthorityOnly, Policy::RefuseAuthorityOnly);
    let before = remotes.snapshot();
    let report = check(&remotes.target(), true).unwrap();
    assert_eq!(
        protection(&report),
        expected_protection(|id| if id.starts_with("protects:refs/heads/") {
            CheckStatus::Unverified
        } else {
            CheckStatus::Passed
        })
    );
    assert_eq!(report.next_steps.len(), 2);
    assert!(report.next_steps[0].starts_with("1. On the code remote"));
    assert!(report.next_steps[0].contains("refs/heads/main"));
    assert!(report.next_steps[1].starts_with("2. On the ticket remote"));
    assert_eq!(refused(&remotes), 2);
    assert_eq!(remotes.snapshot(), before);
    assert_eq!(opted_in(&remotes), (false, false));
}

#[test]
fn hs2_k4nxf9_a_receiver_without_atomic_push_is_refused_before_probing() {
    let remotes = Remotes::new(Policy::RefuseAll, Policy::RefuseAll);
    git(
        &remotes.code_remote,
        &["config", "receive.advertiseAtomic", "false"],
    );
    let report = check(&remotes.target(), true).unwrap();
    let atomic = status(&report, Side::Code, "atomic-push");
    assert_eq!(atomic.status, CheckStatus::Failed);
    assert!(atomic.next_step.as_deref().unwrap().contains("atomic push"));
    for (side, id, status) in protection(&report) {
        let expected = if side == Side::Code {
            CheckStatus::Unverified
        } else {
            CheckStatus::Passed
        };
        assert_eq!(status, expected, "{id}");
    }
    assert!(Remotes::received(&remotes.code_remote).is_empty());
    assert_eq!(refused(&remotes), 3);
    assert_eq!(opted_in(&remotes), (false, false));
}

#[test]
fn hs2_k4nxf9_readiness_preconditions_report_their_next_steps() {
    let remotes = Remotes::new(Policy::RefuseAll, Policy::RefuseAll);
    let mut target = remotes.target();
    target.ticket_branch = "main".to_owned();
    assert!(matches!(
        check(&target, false),
        Err(CommissionError::TicketBranch)
    ));

    git(&remotes.code, &["config", "--unset", "core.hooksPath"]);
    fs::write(remotes.code.join(".git/shallow"), "").unwrap();
    git(
        &remotes.store,
        &[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            "../elsewhere.git",
        ],
    );
    let mut target = remotes.target();
    target.ticket_branch = "refs/heads/absent".to_owned();
    let report = check(&target, true).unwrap();
    assert_eq!(
        status(&report, Side::Code, "history").status,
        CheckStatus::Failed
    );
    assert_eq!(
        status(&report, Side::Code, "hooks").status,
        CheckStatus::Failed
    );
    assert_eq!(
        status(&report, Side::Ticket, "origin").status,
        CheckStatus::Failed
    );
    assert!(
        !report.checks.iter().any(|check| check.side == Side::Ticket
            && check.id != "history"
            && check.id != "origin")
    );
    assert!(report.next_steps[0].contains("--unshallow"));
    assert!(
        report
            .next_steps
            .iter()
            .any(|step| step.contains("core.hooksPath .githooks"))
    );
    assert!(
        report
            .next_steps
            .iter()
            .any(|step| step.contains("one `origin`"))
    );

    fs::remove_file(remotes.code.join(".git/shallow")).unwrap();
    git(
        &remotes.store,
        &[
            "remote",
            "set-url",
            "--delete",
            "--push",
            "origin",
            "elsewhere",
        ],
    );
    let report = check(&target, false).unwrap();
    let branch = status(&report, Side::Ticket, "canonical-branch");
    assert_eq!(branch.status, CheckStatus::Failed);
    assert!(
        branch
            .next_step
            .as_deref()
            .unwrap()
            .contains("refs/heads/absent")
    );
}

#[test]
fn hs2_k4nxf9_an_unreachable_probe_role_stays_unverified() {
    let remotes = Remotes::new(Policy::RefuseAll, Policy::RefuseAll);
    let mut target = remotes.target();
    target.ticket_probe_url = Some(remotes.root.join("missing.git").display().to_string());
    let report = check(&target, true).unwrap();
    let atomic = status(&report, Side::Ticket, "atomic-push");
    assert_eq!(atomic.status, CheckStatus::Unverified);
    assert!(
        protection(&report)
            .iter()
            .filter(|(side, ..)| *side == Side::Ticket)
            .all(|(.., status)| *status == CheckStatus::Unverified)
    );
    assert!(Remotes::received(&remotes.ticket_remote).is_empty());
}
