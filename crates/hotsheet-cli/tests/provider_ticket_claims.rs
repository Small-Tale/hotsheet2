//! HS2-3SJ8JX headless E2E: `claim`, `renew` and `release` with `--connection`, and
//! `resource source status`. These are process claims on provider tickets through the
//! connection's bound claim backend, run through the real binary with an injected
//! `HOTSHEET_HOME`. Two workers share one project-scoped `local` backend; the native
//! credential store is denied. No provider is contacted. Synthetic
//! names only.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

struct Run {
    ok: bool,
    stdout: String,
    stderr: String,
}

fn run(home: &Path, cwd: &Path, args: &[&str]) -> Run {
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .args(args)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_WORKER_ID")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    Run {
        ok: output.status.success(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

fn ok(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let run = run(home, cwd, args);
    assert!(run.ok, "{args:?}: {}{}", run.stdout, run.stderr);
    run.stdout
}

const CONNECTION: &str = "github-demo-claims";

#[test]
fn hs2_3sj8jx_provider_claims_route_through_the_bound_backend_headlessly() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path();
    let project = cwd.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let project_arg = project.to_str().unwrap();
    let a = cwd.join("home-a");
    // A `local` backend is one machine's: two workers on this machine contend through
    // it. Cross-machine contention (Git-ref over a shared remote) is pinned in
    // `hotsheet-resource-claims` (`ticket_claims_tests.rs`).
    let b = a.clone();

    // Unbound: an explicit unsupported error that names the setup command.
    let refused = run(
        &a,
        cwd,
        &[
            "claim",
            "42",
            "--connection",
            CONNECTION,
            "--worker",
            "worker-a",
        ],
    );
    assert!(!refused.ok);
    assert!(refused.stderr.contains("unsupported"), "{}", refused.stderr);
    assert!(
        refused.stderr.contains("resource source bind"),
        "{}",
        refused.stderr
    );

    // A project-scoped local backend is shared by every home that uses this project.
    ok(
        &a,
        cwd,
        &[
            "resource",
            "backend",
            "add",
            "team",
            "--kind",
            "local",
            "--project",
            project_arg,
        ],
    );
    ok(
        &a,
        cwd,
        &[
            "resource",
            "source",
            "bind",
            CONNECTION,
            "--backend",
            "team",
            "--project",
            project_arg,
        ],
    );

    let claimed = ok(
        &a,
        cwd,
        &[
            "claim",
            "42",
            "--connection",
            CONNECTION,
            "--claim-project",
            project_arg,
            "--worker",
            "worker-a",
            "--label",
            "Session A",
        ],
    );
    assert!(
        claimed.contains(&format!("Claimed {CONNECTION}/42 for worker-a")),
        "{claimed}"
    );
    assert!(claimed.contains("exclusive via 'team'"), "{claimed}");

    // Another worker contends and is told who holds it.
    let held = run(
        &b,
        cwd,
        &[
            "claim",
            "42",
            "--connection",
            CONNECTION,
            "--claim-project",
            project_arg,
            "--worker",
            "worker-b",
        ],
    );
    assert!(!held.ok);
    assert!(held.stderr.contains("held_by"), "{}", held.stderr);
    assert!(held.stderr.contains("Session A"), "{}", held.stderr);

    let status: Value = serde_json::from_str(&ok(
        &b,
        cwd,
        &[
            "resource",
            "source",
            "status",
            CONNECTION,
            "42",
            "--worker",
            "worker-b",
            "--project",
            project_arg,
        ],
    ))
    .unwrap();
    assert_eq!(status["holder"]["holder"], "Session A", "{status}");
    assert_eq!(status["holder"]["mine"], false);
    assert_eq!(status["automatic_handoff_safe"], true);
    assert_eq!(status["provisional"], false);
    assert!(!status.to_string().contains("worker-a"), "{status}");

    let renewed = ok(
        &a,
        cwd,
        &[
            "renew",
            "42",
            "--connection",
            CONNECTION,
            "--claim-project",
            project_arg,
            "--worker",
            "worker-a",
        ],
    );
    assert!(renewed.contains("Renewed"), "{renewed}");
    // B never held it from its machine.
    let not_held = run(
        &b,
        cwd,
        &[
            "renew",
            "42",
            "--connection",
            CONNECTION,
            "--claim-project",
            project_arg,
            "--worker",
            "worker-b",
        ],
    );
    assert!(not_held.stderr.contains("not_held"), "{}", not_held.stderr);

    let released = ok(
        &a,
        cwd,
        &[
            "release",
            "42",
            "--connection",
            CONNECTION,
            "--claim-project",
            project_arg,
            "--worker",
            "worker-a",
        ],
    );
    assert!(released.contains("Released"), "{released}");
    let again = ok(
        &a,
        cwd,
        &[
            "release",
            "42",
            "--connection",
            CONNECTION,
            "--claim-project",
            project_arg,
            "--worker",
            "worker-a",
        ],
    );
    assert!(again.contains("holds no live claim"), "{again}");
    ok(
        &b,
        cwd,
        &[
            "claim",
            "42",
            "--connection",
            CONNECTION,
            "--claim-project",
            project_arg,
            "--worker",
            "worker-b",
        ],
    );

    // Local-store-only options are refused with a provider connection.
    for extra in [["--eta", "1h"], ["--no-start", ""]] {
        let mut args = vec!["claim", "7", "--connection", CONNECTION, "--worker", "w"];
        args.extend(extra.iter().filter(|a| !a.is_empty()));
        assert!(!run(&a, cwd, &args).ok, "{args:?}");
    }
}
