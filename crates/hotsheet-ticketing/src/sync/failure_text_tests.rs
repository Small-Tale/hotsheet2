//! HS2-XH61WC: what each sync failure classifier makes of a failed Git step's text. These
//! pins were written before the sync Git adapter returned `Result<GitOutput, GitError>`,
//! so that change cannot move a cycle between Offline, Blocked, PushRaced and Rejected or
//! alter a recorded reason. A spawn failure reads as `error: {io error}`; a run that
//! exited non-zero reads as its raw, untrimmed stderr.

use std::path::Path;

use super::*;

/// The text sync classifies when Git cannot even be started (its directory is missing).
fn spawn_failure_text(root: &Path) -> String {
    let run = git_run(&root.join("missing"), &["fetch", "--quiet"]);
    let Err(failure) = run else {
        panic!("git ran in a missing directory");
    };
    assert!(failure.io_kind().is_some(), "a spawn failure: {failure}");
    failure_text(&failure)
}

#[test]
fn hs2_xh61wc_a_spawn_failure_reads_as_error_and_the_io_error() {
    let dir = tempfile::tempdir().unwrap();
    let text = spawn_failure_text(dir.path());
    let io = crate::git::command()
        .current_dir(dir.path().join("missing"))
        .output()
        .expect_err("no directory to start in");
    assert_eq!(text, format!("error: {io}"));
}

#[test]
fn hs2_xh61wc_an_exit_failure_reads_as_its_raw_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let run = git_run(
        dir.path(),
        &["-c", "alias.f=!printf ' why \\n' >&2; exit 3", "f"],
    );
    let Err(failure) = run else {
        panic!("the alias exits 3");
    };
    assert_eq!(failure.exit_code(), Some(3));
    assert_eq!(failure_text(&failure), " why \n");
}

/// Every classifier treats a spawn failure as a plain outage: no race, no lock, no refusal.
#[test]
fn hs2_xh61wc_classifiers_read_a_spawn_failure_as_an_outage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let text = spawn_failure_text(root);
    assert!(!fetch_ref_raced(&text));
    assert!(!transient_lock_raced(root, &text, SyncLimits::default()));
    assert!(lock_failure(root, "fetch", &text).is_none());
    assert!(crate::sync_locks::locks_in_output(&text).is_empty());
    assert!(!push_was_refused(&text));
    assert_eq!(
        transport_reason("fetch", &text),
        format!("the remote could not be reached during fetch: {text}")
    );
    let (report, detail) = classify_push_failure(root, &text, SyncLimits::default());
    assert_eq!(report, SyncReport::Offline);
    assert_eq!(
        detail.reason.as_deref(),
        Some(format!("the remote could not be reached during push: {text}").as_str())
    );
    assert_eq!(rejection_lines(&text), text);
}

/// A spawn refused for permissions names "permission denied", which reads as an
/// authentication refusal: kept as it was.
#[test]
fn hs2_xh61wc_a_permission_denied_spawn_reads_as_an_authentication_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let text = "error: Permission denied (os error 13)";
    assert_eq!(
        transport_reason("fetch", text),
        "the remote refused authentication during fetch"
    );
    let (report, detail) = classify_push_failure(dir.path(), text, SyncLimits::default());
    assert_eq!(report, SyncReport::Offline);
    assert_eq!(
        detail.reason.as_deref(),
        Some("the remote refused authentication during push")
    );
}

/// End to end: a fetch whose Git cannot start finishes the exchange offline with the
/// spawn failure's text as the reason.
#[test]
fn hs2_xh61wc_an_exchange_whose_fetch_cannot_start_is_offline() {
    let dir = tempfile::tempdir().unwrap();
    let text = spawn_failure_text(dir.path());
    match exchange(&dir.path().join("missing"), SyncLimits::default()) {
        Exchange::Finished(report, detail) => {
            assert_eq!(report, SyncReport::Offline);
            assert_eq!(
                detail.reason,
                Some(format!(
                    "the remote could not be reached during fetch: {text}"
                ))
            );
        }
        Exchange::Raced { reason, .. } => panic!("raced: {reason}"),
    }
}

/// Exit stderr samples keep their classification (the sync suites pin each in context).
#[test]
fn hs2_xh61wc_exit_stderr_samples_keep_their_classification() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let limits = SyncLimits::default();
    let raced = "error: cannot lock ref 'refs/remotes/origin/main': is at 1111 but expected 2222\n";
    assert!(fetch_ref_raced(raced));
    assert_eq!(
        classify_push_failure(root, raced, limits).0,
        SyncReport::PushRaced
    );
    let behind =
        " ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs\n";
    assert_eq!(
        classify_push_failure(root, behind, limits).0,
        SyncReport::PushRaced
    );
    let hook = "remote: no\n ! [remote rejected] main -> main (pre-receive hook declined)\n";
    let (report, detail) = classify_push_failure(root, hook, limits);
    assert_eq!(report, SyncReport::Rejected);
    assert_eq!(
        detail.reason.as_deref(),
        Some("remote: no\n! [remote rejected] main -> main (pre-receive hook declined)")
    );
    let auth = "fatal: Authentication failed for 'https://example.invalid/r.git/'\n";
    assert_eq!(
        transport_reason("fetch", auth),
        "the remote refused authentication during fetch"
    );
    let gone = "fatal: 'origin' does not appear to be a git repository\n";
    assert_eq!(
        transport_reason("fetch", gone),
        "the remote could not be reached during fetch: fatal: 'origin' does not appear to be \
         a git repository"
    );
    assert_eq!(
        transport_reason("push", ""),
        "the remote could not be reached during push"
    );
    let lock = format!(
        "fatal: Unable to create '{}': File exists.\n",
        root.join(".git/index.lock").display()
    );
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/index.lock"), "held\n").unwrap();
    let (report, _) = lock_failure(root, "fetch", &lock).expect("a held lock blocks");
    assert_eq!(report, SyncReport::Blocked);
}
