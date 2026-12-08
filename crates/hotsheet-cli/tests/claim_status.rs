//! HS2-K6KG1T: the reported CLI sequence on a real binary and an isolated store. A claim
//! starts a Not Started or Backlog ticket unless `--no-start` (HS2-QZVKDV), a phase edit keeps
//! the claim and starts open unstarted work, a phase edit on closed work is refused, and an
//! edit that ends a claim says so.

use assert_cmd::Command;
use predicates::prelude::*;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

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
        fixture.hs().arg("init").assert().success();
        fixture
    }

    fn hs(&self) -> Command {
        let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
        cmd.arg("--test-fixture-credentials")
            .env("HOTSHEET_HOME", self.home.path())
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

    fn new_ticket(&self, title: &str, status: Option<&str>) -> String {
        let out = self.run(&["new", "--title", title]).success();
        let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        let slug = stdout.split_whitespace().nth(1).unwrap().to_string();
        if let Some(status) = status {
            self.run(&["edit", &slug, "--status", status]).success();
        }
        slug
    }

    fn show(&self, slug: &str) -> String {
        let out = self.run(&["show", slug]).success();
        String::from_utf8(out.get_output().stdout.clone()).unwrap()
    }

    fn claimed(&self) -> String {
        let out = self.run(&["ls", "--claimed"]).success();
        String::from_utf8(out.get_output().stdout.clone()).unwrap()
    }
}

fn field<'a>(show: &'a str, name: &str) -> Option<&'a str> {
    show.lines()
        .find_map(|line| line.strip_prefix(&format!("{name}: ")))
}

#[test]
fn hs2_k6kg1t_claim_starts_backlog_and_phase_edits_keep_the_claim() {
    let f = Fixture::new();
    for status in ["backlog", "not_started"] {
        let slug = f.new_ticket(&format!("from {status}"), Some(status));
        f.run(&["claim", &slug, "--worker", "w", "--eta", "2h"])
            .success()
            .stdout(predicate::str::contains(format!("Claimed {slug} for w")))
            .stdout(predicate::str::contains("Phase: analyzing"));
        let shown = f.show(&slug);
        assert_eq!(field(&shown, "status"), Some("started"), "{shown}");
        assert_eq!(field(&shown, "started_phase"), Some("analyzing"));

        f.run(&["edit", &slug, "--started-phase", "working"])
            .success()
            .stdout(predicate::str::contains(format!("Updated {slug}")))
            .stderr(predicate::str::contains("Released").not());
        assert!(f.claimed().contains(&slug), "the claim survives the edit");
        let shown = f.show(&slug);
        assert_eq!(field(&shown, "started_phase"), Some("working"));
        assert!(shown.contains("Started phase changed from Analyzing to Working"));
    }
}

#[test]
fn hs2_cm8tp8_closed_backlog_requires_reopening_before_exact_claim() {
    let f = Fixture::new();
    let duplicate = f.new_ticket("A synthetic duplicate", Some("backlog"));
    let ordinary = f.new_ticket("B synthetic ordinary Backlog", Some("backlog"));
    f.run(&[
        "close",
        &duplicate,
        "--reason",
        "duplicate",
        "--duplicate-of",
        &ordinary,
    ])
    .success();
    let closed = f.show(&duplicate);
    assert_eq!(field(&closed, "status"), Some("backlog"));
    assert_eq!(field(&closed, "close_reason"), Some("duplicate"));

    f.run(&["ls", "--open", "--sort", "title", "--limit", "1"])
        .success()
        .stdout(predicate::str::contains(&ordinary))
        .stdout(predicate::str::contains(&duplicate).not());
    f.run(&["claim", &duplicate, "--worker", "w"])
        .failure()
        .stderr(predicate::str::contains("ticket is not open"));
    assert_eq!(f.show(&duplicate), closed);

    f.run(&["claim", &ordinary, "--worker", "w"]).success();
    assert_eq!(field(&f.show(&ordinary), "status"), Some("started"));
    f.run(&["edit", &duplicate, "--status", "not_started"])
        .success();
    f.run(&["claim", &duplicate, "--worker", "w"]).success();
    let reopened = f.show(&duplicate);
    assert_eq!(field(&reopened, "status"), Some("started"));
    assert_eq!(field(&reopened, "close_reason"), None);
    assert_eq!(field(&reopened, "closed_at"), None);
    assert_eq!(field(&reopened, "duplicate_of"), None);
}

/// HS2-QZVKDV: a phase edit alone starts open unstarted work at that phase; closed work
/// refuses it and writes nothing.
#[test]
fn hs2_qzvkdv_phase_edit_starts_open_work_and_is_refused_on_closed_work() {
    let f = Fixture::new();
    for status in ["backlog", "not_started"] {
        let slug = f.new_ticket(&format!("unclaimed {status}"), Some(status));
        f.run(&["edit", &slug, "--started-phase", "working"])
            .success()
            .stdout(predicate::str::contains(format!("Updated {slug}")));
        let shown = f.show(&slug);
        assert_eq!(field(&shown, "status"), Some("started"), "{shown}");
        assert_eq!(field(&shown, "started_phase"), Some("working"));
    }
    let done = f.new_ticket("finished work", Some("completed"));
    let before = f.show(&done);
    f.run(&["edit", &done, "--started-phase", "working"])
        .failure()
        .stderr(predicate::str::contains("not Started"))
        .stdout(predicate::str::contains("Updated").not());
    assert_eq!(f.show(&done), before);
}

/// HS2-QZVKDV: `claim --no-start` leases a Not Started ticket without starting it; the
/// claim survives ordinary edits; release leaves it Not Started; a phase edit starts it.
#[test]
fn hs2_qzvkdv_claim_no_start_leases_without_starting() {
    let f = Fixture::new();
    let slug = f.new_ticket("prepare only", None);
    f.run(&["claim", &slug, "--worker", "rule", "--no-start"])
        .success()
        .stdout(predicate::str::contains(format!("Claimed {slug} for rule")))
        .stdout(predicate::str::contains("Not started"))
        .stdout(predicate::str::contains("Phase:").not());
    let shown = f.show(&slug);
    assert_eq!(field(&shown, "status"), Some("not_started"), "{shown}");
    assert_eq!(field(&shown, "started_phase"), None);
    assert!(!shown.contains("Status changed"), "{shown}");
    assert!(f.claimed().contains(&slug));
    f.run(&["edit", &slug, "--priority", "high"])
        .success()
        .stderr(predicate::str::contains("Released").not());
    assert!(f.claimed().contains(&slug), "an edit keeps the claim");
    f.run(&["release", &slug, "--worker", "rule"]).success();
    assert_eq!(field(&f.show(&slug), "status"), Some("not_started"));
    assert!(!f.claimed().contains(&slug));

    // Working it: a phase edit under the same claim starts it and keeps the claim.
    let worked = f.new_ticket("work it", None);
    f.run(&["claim", &worked, "--worker", "rule", "--no-start"])
        .success();
    f.run(&["edit", &worked, "--started-phase", "working"])
        .success();
    let shown = f.show(&worked);
    assert_eq!(field(&shown, "status"), Some("started"));
    assert_eq!(field(&shown, "started_phase"), Some("working"));
    assert!(f.claimed().contains(&worked));

    // HS2-GC7T9C: Backlog stays Backlog under the opt-out, and an edit keeps the claim.
    let backlog = f.new_ticket("someday", Some("backlog"));
    f.run(&["claim", &backlog, "--worker", "rule", "--no-start"])
        .success()
        .stdout(predicate::str::contains(format!(
            "Claimed {backlog} for rule"
        )));
    f.run(&["edit", &backlog, "--priority", "high"])
        .success()
        .stderr(predicate::str::contains("Released").not());
    let shown = f.show(&backlog);
    assert_eq!(field(&shown, "status"), Some("backlog"), "{shown}");
    assert!(
        f.claimed().contains(&backlog),
        "an edit keeps the Backlog claim"
    );
    f.run(&["release", &backlog, "--worker", "rule"]).success();
    assert_eq!(field(&f.show(&backlog), "status"), Some("backlog"));
    // --start and --no-start conflict.
    f.run(&["claim", &slug, "--worker", "rule", "--start", "--no-start"])
        .failure();
}

#[test]
fn hs2_k6kg1t_claim_matrix_over_states_and_repeats() {
    let f = Fixture::new();
    // Closed tickets are refused and stay closed.
    for status in ["completed", "archive"] {
        let slug = f.new_ticket(&format!("closed {status}"), Some(status));
        f.run(&["claim", &slug, "--worker", "w"])
            .failure()
            .stderr(predicate::str::contains("not open"));
        assert_eq!(field(&f.show(&slug), "status"), Some(status));
    }

    // Repeat, release, reclaim, and another worker's live claim.
    let slug = f.new_ticket("cycle", Some("backlog"));
    f.run(&["claim", &slug, "--worker", "w1"]).success();
    f.run(&["claim", &slug, "--worker", "w1"]).success();
    f.run(&["edit", &slug, "--started-phase", "planning"])
        .success();
    f.run(&["claim", &slug, "--worker", "w2"])
        .failure()
        .stderr(predicate::str::contains("claimed by 'w1'"));
    f.run(&["release", &slug, "--worker", "w1"]).success();
    f.run(&["claim", &slug, "--worker", "w2"]).success();
    let shown = f.show(&slug);
    assert_eq!(field(&shown, "status"), Some("started"));
    assert_eq!(field(&shown, "started_phase"), Some("planning"));
    assert_eq!(field(&shown, "claim_count"), Some("2"));

    // Moving the claimed ticket to Backlog ends the claim and says so.
    f.run(&["edit", &slug, "--status", "backlog"])
        .success()
        .stderr(predicate::str::contains(format!(
            "Released w2's claim on {slug}"
        )));
    assert!(!f.claimed().contains(&slug));

    // HS2-K6Q8TW: claim-next skips a Backlog ticket; an exact claim starts it.
    let g = Fixture::new();
    let parked = g.new_ticket("only backlog", Some("backlog"));
    g.run(&["claim-next", "--worker", "w"])
        .success()
        .stdout(predicate::str::contains("No claimable tickets."));
    assert_eq!(field(&g.show(&parked), "status"), Some("backlog"));
    let ready = g.new_ticket("ready", None);
    g.run(&["claim-next", "--worker", "w"])
        .success()
        .stdout(predicate::str::contains(format!("Claimed {ready}")));
    g.run(&["claim", &parked, "--worker", "w2"]).success();
    assert_eq!(field(&g.show(&parked), "status"), Some("started"));
    g.run(&["edit", &parked, "--started-phase", "working"])
        .success();
    assert!(g.claimed().contains(&parked));
}
