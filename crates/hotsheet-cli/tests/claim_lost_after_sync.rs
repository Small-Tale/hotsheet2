//! HS2-0M383C headless E2E: two clones of one bare ticket-store remote with no bound claim
//! backend, each under its own machine home (so its own host id), claim the same ticket
//! between syncs. After the pulling sync on the first clone, its worker learns of the loss on
//! its next command that names it, once, and the recorded Release says it was lost after a
//! sync. Synthetic names only; the native credential store is denied.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn cli(home: &Path, store: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
    command
        .arg("-C")
        .arg(store)
        .args(args)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .env_remove("HOTSHEET_WORKER_ID")
        .current_dir(store)
        .stdin(Stdio::null());
    command
}

fn ok(output: Output) -> (String, String) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn refused(output: Output) -> String {
    assert!(
        !output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8(output.stderr).unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let status = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

struct Fleet {
    _root: tempfile::TempDir,
    home_a: PathBuf,
    home_b: PathBuf,
    a: PathBuf,
    b: PathBuf,
    slug: String,
}

fn identity(dir: &Path, name: &str) {
    git(dir, &["config", "user.name", name]);
    git(
        dir,
        &["config", "user.email", &format!("{name}@example.invalid")],
    );
    git(dir, &["config", "maintenance.auto", "false"]);
}

/// An unbound store on two machines: `a` created and published one ticket; `b` cloned it.
fn fleet() -> Fleet {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("store.git");
    let (a, b) = (root.path().join("a.hs2"), root.path().join("b.hs2"));
    let (home_a, home_b) = (root.path().join("home-a"), root.path().join("home-b"));
    git(
        root.path(),
        &[
            "init",
            "--quiet",
            "--bare",
            "-b",
            "main",
            bare.to_str().unwrap(),
        ],
    );
    std::fs::create_dir_all(&a).unwrap();
    ok(cli(&home_a, &a, &["init", "--prefix", "CL"])
        .output()
        .unwrap());
    identity(&a, "a");
    git(&a, &["remote", "add", "origin", bare.to_str().unwrap()]);
    let (created, _) = ok(
        cli(&home_a, &a, &["new", "--title", "synthetic shared ticket"])
            .output()
            .unwrap(),
    );
    let slug = created
        .split_whitespace()
        .find(|word| word.starts_with("CL-"))
        .expect("created slug")
        .to_owned();
    git(&a, &["add", "-A"]);
    git(&a, &["commit", "-q", "--allow-empty", "-m", "seed"]);
    // The isolated Git config may name the first branch `master`; the remote's is `main`.
    git(&a, &["branch", "-M", "main"]);
    git(&a, &["push", "-q", "-u", "origin", "main"]);
    git(
        root.path(),
        &["clone", "-q", bare.to_str().unwrap(), b.to_str().unwrap()],
    );
    identity(&b, "b");
    Fleet {
        _root: root,
        home_a,
        home_b,
        a,
        b,
        slug,
    }
}

const TOLD: &str = "warning: Hot Sheet: your claim on";

#[test]
fn hs2_0m383c_a_cli_worker_is_told_once_that_a_sync_gave_its_claim_away() {
    let f = fleet();
    let slug = f.slug.as_str();
    // Both machines claim between syncs; b's claim is the newer one and syncs first.
    ok(
        cli(&f.home_a, &f.a, &["claim", slug, "--worker", "worker-a"])
            .output()
            .unwrap(),
    );
    ok(
        cli(&f.home_b, &f.b, &["claim", slug, "--worker", "worker-b"])
            .output()
            .unwrap(),
    );
    ok(cli(&f.home_b, &f.b, &["sync"]).output().unwrap());
    ok(cli(&f.home_a, &f.a, &["sync"]).output().unwrap());

    // A command that names no worker, or another worker, tells nobody.
    let (_, quiet) = ok(cli(&f.home_a, &f.a, &["show", slug]).output().unwrap());
    assert!(!quiet.contains(TOLD), "{quiet}");
    let other = cli(&f.home_a, &f.a, &["show", slug])
        .env("HOTSHEET_WORKER_ID", "worker-z")
        .output()
        .unwrap();
    let (_, quiet) = ok(other);
    assert!(!quiet.contains(TOLD), "{quiet}");

    // The loser's next command that names it (here `show` through HOTSHEET_WORKER_ID) is told.
    let (shown, told) = ok(cli(&f.home_a, &f.a, &["show", slug])
        .env("HOTSHEET_WORKER_ID", "worker-a")
        .output()
        .unwrap());
    assert!(told.contains(&format!("{TOLD} {slug} was lost")), "{told}");
    assert!(told.contains("(worker-b)"), "{told}");
    // The history marks the release as lost, not one the worker issued.
    assert!(shown.contains("reason: lost_after_sync"), "{shown}");
    assert!(shown.contains("holder: worker-b"), "{shown}");

    // Told once; every refused renew still names the loss.
    for _ in 0..2 {
        let error = refused(
            cli(&f.home_a, &f.a, &["renew", slug, "--worker", "worker-a"])
                .output()
                .unwrap(),
        );
        assert!(!error.contains(TOLD), "{error}");
        assert!(
            error.contains("lost to 'worker-b' on another machine after a sync"),
            "{error}"
        );
    }
    // Once the marked release reaches the winner's machine, the winner works on, untold.
    ok(cli(&f.home_a, &f.a, &["sync"]).output().unwrap());
    ok(cli(&f.home_b, &f.b, &["sync"]).output().unwrap());
    let (_, winner) = ok(
        cli(&f.home_b, &f.b, &["renew", slug, "--worker", "worker-b"])
            .output()
            .unwrap(),
    );
    assert!(!winner.contains(TOLD), "{winner}");
}

/// HS2-0M383C: the notice reaches an AI actor whose id is the losing worker's, on a write
/// that names no `--worker` (the usual `edit … --actor-id` of an agent).
#[test]
fn hs2_0m383c_an_ai_actors_edit_is_told_of_its_lost_claim() {
    let f = fleet();
    let slug = f.slug.as_str();
    ok(
        cli(&f.home_a, &f.a, &["claim", slug, "--worker", "worker-a"])
            .output()
            .unwrap(),
    );
    ok(
        cli(&f.home_b, &f.b, &["claim", slug, "--worker", "worker-b"])
            .output()
            .unwrap(),
    );
    ok(cli(&f.home_b, &f.b, &["sync"]).output().unwrap());
    ok(cli(&f.home_a, &f.a, &["sync"]).output().unwrap());
    let edit = |phase: &str| {
        cli(
            &f.home_a,
            &f.a,
            &[
                "edit",
                slug,
                "--started-phase",
                phase,
                "--actor-role",
                "ai",
                "--actor-id",
                "worker-a",
            ],
        )
        .output()
        .unwrap()
    };
    // A regular handoff note remains valid, and receives the once-only notice.
    let (_, first) = ok(cli(
        &f.home_a,
        &f.a,
        &[
            "edit",
            slug,
            "--note",
            "synthetic handoff",
            "--actor-role",
            "ai",
            "--actor-id",
            "worker-a",
        ],
    )
    .output()
    .unwrap());
    assert!(
        first.contains(&format!("{TOLD} {slug} was lost")),
        "{first}"
    );
    // HS2-NMZX5D: even after the notice is consumed, trying to record progress after
    // losing the claim must not succeed. The durable history names the loss every time.
    for phase in ["working", "initial_testing"] {
        let error = refused(edit(phase));
        assert!(!error.contains(TOLD), "{error}");
        assert!(
            error.contains("your claim was lost to 'worker-b'"),
            "{error}"
        );
    }
    let (shown, _) = ok(cli(&f.home_a, &f.a, &["show", slug]).output().unwrap());
    assert!(shown.contains("started_phase: analyzing"), "{shown}");
    // A human's administrative phase edit remains available, even with the same actor id.
    ok(cli(
        &f.home_a,
        &f.a,
        &[
            "edit",
            slug,
            "--started-phase",
            "planning",
            "--actor-role",
            "human",
            "--actor-id",
            "worker-a",
        ],
    )
    .output()
    .unwrap());
}
