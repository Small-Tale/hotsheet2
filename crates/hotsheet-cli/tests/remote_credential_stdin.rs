//! HS2-8HREQ8: real CLI coverage of streamed pairing-bundle validation before discovery.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;

use assert_cmd::Command;
use serde_json::json;

const BUNDLED_ID: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
const OTHER_ID: &str = "01BX5ZZKBKACTAV9WEVGEMMVRZ";
const MALFORMED_REGISTRY: &[u8] = b"not valid fixture JSON\n";
const INVALID_CA: &str = "synthetic unusable CA marker";

fn assert_refusal(home: &Path, input: Vec<u8>, expected_id: &str, diagnostic: &str) {
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("-C")
        .arg(home)
        .args([
            "remote",
            "register",
            "--label",
            "Synthetic peer",
            "--bundle",
            "-",
            "--expected-server-id",
            expected_id,
        ])
        .env_clear()
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(home.join("remote-stdin-%p-%m.profraw")),
        )
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .current_dir(home)
        .write_stdin(input)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.stdout.is_empty(), "refusal emitted stdout");
    assert!(
        !stderr.contains(INVALID_CA),
        "refusal echoed bundle material"
    );
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains(diagnostic), "{stderr}");
    assert_eq!(
        std::fs::read(home.join("remotes.json")).unwrap(),
        MALFORMED_REGISTRY
    );
}

#[test]
fn hs2_8hreq8_streamed_pairing_bundle_validates_before_registry_lookup() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("remotes.json"), MALFORMED_REGISTRY).unwrap();
    // The bundle has no usable credentials. After input validation, registration
    // without an explicit binding id reaches the malformed registry before discovery.
    let bundle = serde_json::to_vec(&json!({
        "format": "hotsheet-pairing-bundle/v1",
        "server_id": BUNDLED_ID,
        "device": "synthetic-device",
        "origin": "https://127.0.0.1:1",
        "credentials": {"ca_pem": INVALID_CA},
    }))
    .unwrap();

    assert_refusal(
        home.path(),
        b"{not valid JSON".to_vec(),
        BUNDLED_ID,
        "invalid remote credential input",
    );
    assert_refusal(
        home.path(),
        bundle.clone(),
        OTHER_ID,
        "the pairing bundle names another server id than --expected-server-id",
    );

    let mut at_limit = bundle;
    at_limit.resize(400 * 1024, b' ');
    assert_refusal(
        home.path(),
        at_limit.clone(),
        BUNDLED_ID,
        "remote registry is malformed",
    );
    at_limit.push(b' ');
    assert_refusal(
        home.path(),
        at_limit,
        BUNDLED_ID,
        "remote credential input is too large",
    );
}
