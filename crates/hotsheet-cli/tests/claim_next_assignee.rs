//! HS2-NHEJ10: `claim-next --assignee <email|me>` and `--unassigned` drain one person's
//! queue (docs/10 §10.4) on the real binary and an isolated store and home.

use assert_cmd::Command;
use hotsheet_ticketing::git as hotsheet_git;
use predicates::prelude::*;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

const ME: &str = "dana@example.invalid";
const OTHER: &str = "sam@example.invalid";

struct Fixture {
    home: tempfile::TempDir,
    store: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            home: tempfile::tempdir().unwrap(),
            store: tempfile::tempdir().unwrap(),
        };
        fixture.run(&["init"]).success();
        fixture
    }

    fn hs(&self) -> Command {
        let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
        cmd.arg("--test-fixture-credentials")
            .env("HOTSHEET_HOME", self.home.path())
            // No machine identity leaks in: `me` resolves only from the store's own config.
            .env(
                "GIT_CONFIG_GLOBAL",
                self.home.path().join("no-global-gitconfig"),
            )
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .env_remove("HOTSHEET_WORKER_ID")
            .arg("-C")
            .arg(self.store.path());
        cmd
    }

    fn run(&self, args: &[&str]) -> assert_cmd::assert::Assert {
        self.hs().args(args).assert()
    }

    fn new_ticket(&self, title: &str, assignee: Option<&str>) -> String {
        let out = self.run(&["new", "--title", title]).success();
        let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        let slug = stdout.split_whitespace().nth(1).unwrap().to_string();
        if let Some(assignee) = assignee {
            self.run(&["assign", &slug, "--to", assignee]).success();
        }
        slug
    }

    fn set_store_email(&self, email: &str) {
        let store = self.store.path();
        if !store.join(".git").exists() {
            assert!(
                hotsheet_git::command_in(store)
                    .args(["init", "-q"])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        assert!(
            hotsheet_git::command_in(store)
                .args(["config", "user.email", email])
                .status()
                .unwrap()
                .success()
        );
    }
}

#[test]
fn hs2_nhej10_claim_next_drains_only_the_scoped_queue() {
    let f = Fixture::new();
    let other = f.new_ticket("other's work", Some(OTHER));
    let mine = f.new_ticket("my work", Some(ME));
    let nobody = f.new_ticket("unowned work", None);

    f.run(&["claim-next", "--worker", "w", "--assignee", ME])
        .success()
        .stdout(predicate::str::contains(format!("Claimed {mine} for w")));
    f.run(&["claim-next", "--worker", "w", "--assignee", ME])
        .success()
        .stdout(predicate::str::contains(format!(
            "No claimable tickets assigned to {ME}."
        )));
    f.run(&["claim-next", "--worker", "w", "--unassigned"])
        .success()
        .stdout(predicate::str::contains(format!("Claimed {nobody} for w")));
    f.run(&["claim-next", "--worker", "w", "--unassigned"])
        .success()
        .stdout(predicate::str::contains("No claimable unassigned tickets."));
    // Assignment is not a lease: the unscoped queue still takes someone else's ticket.
    f.run(&["claim-next", "--worker", "w"])
        .success()
        .stdout(predicate::str::contains(format!("Claimed {other} for w")));
}

#[test]
fn hs2_nhej10_me_uses_the_store_email_and_refuses_when_unset() {
    let f = Fixture::new();
    let mine = f.new_ticket("my work", Some(ME));
    f.new_ticket("other's work", Some(OTHER));

    f.run(&["claim-next", "--worker", "w", "--assignee", "me"])
        .failure()
        .stderr(predicate::str::contains("cannot resolve 'me'"));

    f.set_store_email(ME);
    f.run(&["claim-next", "--worker", "w", "--assignee", "me"])
        .success()
        .stdout(predicate::str::contains(format!("Claimed {mine} for w")));
}

#[test]
fn hs2_nhej10_assignee_and_unassigned_are_mutually_exclusive() {
    let f = Fixture::new();
    f.new_ticket("work", None);
    f.run(&[
        "claim-next",
        "--worker",
        "w",
        "--assignee",
        ME,
        "--unassigned",
    ])
    .failure()
    .stderr(predicate::str::contains("cannot be used with"));
    // Nothing was claimed by the refused call.
    f.run(&["ls", "--claimed"])
        .success()
        .stdout(predicate::str::contains("work").not());
}
