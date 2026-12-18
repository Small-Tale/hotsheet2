//! HS2-TRP2MJ: a worker records the worktree it works an assignment in through the
//! real CLI. Synthetic tickets and a disposable project only.

#[allow(dead_code)] // HS2-TRP2MJ: shared process fixture also provides unused helpers.
#[path = "support/coordination.rs"]
mod support;

use support::{Fixture, git};

fn strs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

fn rejects(f: &Fixture, args: &[&str], expected: &str) {
    let args = f.coord(args);
    let out = f
        .command(&args.iter().map(String::as_str).collect::<Vec<_>>())
        .output()
        .unwrap();
    assert!(!out.status.success(), "unexpected success");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(expected), "{stderr}");
}

#[test]
fn hs2_trp2mj_a_worker_records_its_worktree_with_the_assignment() {
    let f = Fixture::new();
    for (role, id, session) in [
        ("integrator", "integrator", "root"),
        ("worker", "worker", "worker-session"),
    ] {
        f.run(&["register", "--role", role, "--id", id, "--session", session]);
    }
    let ticket = f.ticket();
    let base = git(&f.project, &["rev-parse", "HEAD"]);
    f.assign("work", &ticket, &base, "root");
    f.cli(&["claim", &ticket.slug, "--worker", "worker", "--eta", "10m"]);
    let tree = f.project.join("synthetic-tree");
    std::fs::create_dir(&tree).unwrap();
    let accept = |session: &str, worktree: &str| {
        vec![
            "worker".to_owned(),
            "--id".into(),
            "worker".into(),
            "--session".into(),
            session.into(),
            "--assignment".into(),
            "work".into(),
            "--phase".into(),
            "accepted".into(),
            "--worktree".into(),
            worktree.into(),
        ]
    };
    // A path that is not an existing directory is refused before anything changes.
    let missing = f.project.join("no-such-tree");
    rejects(
        &f,
        &strs(&accept("worker-session", missing.to_str().unwrap())),
        "worktree must be an existing directory",
    );
    assert_eq!(f.run(&["status"]).state.assignments["work"].worktree, None);
    // Accepted without the flag: absent.
    f.run(&[
        "worker",
        "--id",
        "worker",
        "--session",
        "worker-session",
        "--assignment",
        "work",
        "--phase",
        "accepted",
    ]);
    assert_eq!(f.run(&["status"]).state.assignments["work"].worktree, None);
    // Recorded by its resolved path; the same again changes nothing.
    let resolved = hotsheet_sync::paths::canonicalize(&tree)
        .unwrap()
        .display()
        .to_string();
    f.run(&strs(&accept("worker-session", tree.to_str().unwrap())));
    let first = f.run(&["status"]);
    assert_eq!(
        first.state.assignments["work"].worktree.as_deref(),
        Some(resolved.as_str())
    );
    f.run(&strs(&accept("worker-session", tree.to_str().unwrap())));
    let again = f.run(&["status"]);
    assert_eq!(
        again.state.assignments["work"],
        first.state.assignments["work"]
    );
    // Another session of the worker may not record it.
    rejects(
        &f,
        &strs(&accept("stale-session", tree.to_str().unwrap())),
        "another session",
    );
    assert_eq!(
        f.run(&["status"]).state.assignments["work"]
            .worktree
            .as_deref(),
        Some(resolved.as_str())
    );
}

/// HS2-F27PB6: `coordination register` records the checkout root of the directory it runs
/// in, with no flag; `coordination workers` shows it only once validated as this project's
/// repository or a linked worktree, and never shows a foreign repository's path.
#[test]
fn hs2_f27pb6_register_records_the_working_checkout_and_workers_validates_it() {
    let f = Fixture::new();
    let worktree = f.root.path().join("project-agent");
    git(
        &f.project,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "agent/a",
            worktree.to_str().unwrap(),
        ],
    );
    let nested = worktree.join("nested");
    std::fs::create_dir(&nested).unwrap();
    let foreign = f.root.path().join("foreign");
    std::fs::create_dir(&foreign).unwrap();
    git(&foreign, &["init", "-q", "-b", "main"]);
    let register = |id: &str, cwd: &std::path::Path| {
        let args = f.coord(&[
            "register",
            "--role",
            "worker",
            "--id",
            id,
            "--session",
            "s1",
            "--route",
            "human",
        ]);
        let out = f.command(&strs(&args)).current_dir(cwd).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    register("synthetic-linked", &nested);
    register("synthetic-foreign", &foreign);
    let state = f.run(&["status"]).state;
    let resolved = hotsheet_sync::paths::canonicalize(&worktree).unwrap();
    assert_eq!(
        state.workers["synthetic-linked"].checkout.as_deref(),
        Some(resolved.to_str().unwrap()),
        "the root of the working directory's checkout, not the --project path"
    );
    let workers = f.cli(&strs(&f.coord(&["workers", "--wait-ms", "0"])));
    assert!(!workers.contains(foreign.to_str().unwrap()));
    let view: serde_json::Value = serde_json::from_str(&workers).unwrap();
    let location = |id: &str| {
        view["workers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()["location"]
            .clone()
    };
    assert_eq!(location("synthetic-linked")["state"], "checkout");
    assert_eq!(location("synthetic-linked")["branch"], "agent/a");
    assert_eq!(location("synthetic-linked")["path"], "../project-agent");
    assert_eq!(
        location("synthetic-foreign"),
        serde_json::json!({"state": "unknown"})
    );
}
