//! Real CLI coverage of machine query refusals before remote registry resolution.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;
use std::process::{Command, Stdio};

fn assert_refusal(home: &Path, args: &[&str], code: i32, diagnostics: &[&str]) {
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("-C")
        .arg(home)
        .args(["--actor-role", "ai", "--actor-id", "remote-machine-fixture"])
        .args(["remote", "machine", "01ARZ3NDEKTSV4RRFFQ69G5FAV"])
        .args(args)
        .env_clear()
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(home.join("remote-arguments-%p-%m.profraw")),
        )
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .current_dir(home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{args:?}: {stderr}");
    assert!(output.stdout.is_empty(), "{args:?} emitted stdout");
    for diagnostic in diagnostics {
        assert!(stderr.contains(diagnostic), "{args:?}: {stderr}");
    }
}

#[test]
fn hs2_q1a4ex_machine_argument_refusals_precede_registry_lookup() {
    let home = tempfile::tempdir().unwrap();
    let registry = home.path().join("remotes.json");
    let malformed = b"not valid fixture JSON\n";
    std::fs::write(&registry, malformed).unwrap();

    // Both flag dependency errors come from Clap, before running the subcommand.
    assert_refusal(
        home.path(),
        &["--cpu", "--wait-seconds", "1"],
        2,
        &["required arguments were not provided", "--after"],
    );
    assert_refusal(
        home.path(),
        &["--claims", "synthetic-resource"],
        2,
        &["required arguments were not provided", "--capacity"],
    );

    // After Clap accepts these forms, the machine selector rejects the cursor.
    assert_refusal(
        home.path(),
        &["--cpu", "--capacity", "--after", "7", "--wait-seconds", "1"],
        1,
        &["after (a cursor) needs exactly one of cpu or capacity"],
    );
    assert_refusal(
        home.path(),
        &["--cpu", "--after", "not-a-seq", "--wait-seconds", "1"],
        1,
        &["after with cpu is a frame seq number"],
    );

    // A valid request reaches the registry and sees its distinct error without network access.
    assert_refusal(
        home.path(),
        &["--cpu", "--after", "7", "--wait-seconds", "1"],
        1,
        &["remote registry is malformed"],
    );
    assert_eq!(std::fs::read(&registry).unwrap().as_slice(), malformed);
}
