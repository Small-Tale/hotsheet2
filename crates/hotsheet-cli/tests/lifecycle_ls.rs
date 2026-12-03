//! HS2-GSM9AG: `hotsheet-cli ls --is` filters by the web search's `is:` states through the
//! index, with the same contract as the server's `is=` filter.

#[path = "../../test-support/process_home.rs"]
mod process_home;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use assert_cmd::Command;
use predicates::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn cli(store: &Path) -> Command {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    // HS2-RMHAJR: removed when the test process exits.
    let home = HOME.get_or_init(|| process_home::process_home("hotsheet-cli-lifecycle-tests-"));
    let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
    cmd.arg("--test-fixture-credentials")
        .current_dir(store)
        .env("HOTSHEET_HOME", home)
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .env_remove("HOTSHEET_STORE")
        .arg("-C")
        .arg(store);
    cmd
}

fn stdout(store: &Path, args: &[&str]) -> String {
    let out = cli(store).args(args).assert().success();
    String::from_utf8(out.get_output().stdout.clone()).unwrap()
}

fn new_ticket(store: &Path, title: &str) -> String {
    stdout(store, &["new", "--title", title])
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_string()
}

#[test]
fn hs2_gsm9ag_ls_is_filters_every_listed_state() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    cli(store)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let queued = new_ticket(store, "Synthetic queued");
    let started = new_ticket(store, "Synthetic started");
    let backlog = new_ticket(store, "Synthetic backlog");
    cli(store)
        .args(["edit", &started, "--status", "started", "--up-next"])
        .assert()
        .success();
    cli(store)
        .args(["edit", &backlog, "--status", "backlog"])
        .assert()
        .success();

    let open = stdout(store, &["ls", "--is", "open"]);
    assert!(open.contains(&queued) && open.contains(&started) && !open.contains(&backlog));
    // Repeatable and comma-separated forms are one conjunction.
    let both = stdout(store, &["ls", "--is", "open,up-next"]);
    assert!(both.contains(&started) && !both.contains(&queued));
    assert_eq!(
        stdout(store, &["ls", "--is", "open", "--is", "up-next"]),
        both
    );
    let backlogged = stdout(store, &["ls", "--is", "backlogged"]);
    assert!(backlogged.contains(&backlog) && !backlogged.contains(&queued));
    assert_eq!(
        stdout(store, &["ls", "--is", "started,backlog"]).trim(),
        "(no tickets)"
    );
    // `active` needs a live claim.
    assert!(!stdout(store, &["ls", "--is", "active"]).contains(&started));
    cli(store)
        .args(["claim", &started, "--worker", "fixture-worker"])
        .assert()
        .success();
    assert!(stdout(store, &["ls", "--is", "active"]).contains(&started));

    cli(store)
        .args(["ls", "--is", "waiting-on-you"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "unsupported is value 'waiting-on-you'",
        ));
}
