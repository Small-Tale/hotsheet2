//! Real CLI coverage of binding-scoped, machine-local remote project selection.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

fn binding(id: &str, origin: &str, checkouts: &[&str]) -> Value {
    let identity = json!({"server_id": id, "ca_fingerprint": null});
    let checkouts: Vec<_> = checkouts
        .iter()
        .map(|id| json!({"id": id, "name": id, "sources": [], "state": "available"}))
        .collect();
    json!({
        "id": id, "label": "Synthetic peer", "origin": origin, "identity": identity,
        "revision": 1, "revoked": false, "credential_ref": format!("remote-{id}-1"),
        "observation_generation": id, "last_failure": null, "checked_at_ms": 1, "confirmed_at_ms": 1,
        "history": [{"revision": 1, "origin": origin, "identity": identity, "reviewed_at_ms": 1}],
        "checkouts": checkouts,
    })
}

fn remote(home: &Path, args: &[&str]) -> Output {
    Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("-C")
        .arg(home)
        .arg("remote")
        .args(args)
        .env_clear()
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(home.join("selected-projects-%p-%m.profraw")),
        )
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .current_dir(home)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn remote_json(home: &Path, args: &[&str]) -> Value {
    let output = remote(home, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn hs2_0rq994_remote_selection_requires_the_exact_confirmed_binding() {
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path();
    let registry = home.join("remotes.json");
    let first = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let second = "01M7S5JGSGWFWB3A2WHJ0P2NTC";
    let shared = "shared-checkout";
    let first_only = "first-only-checkout";
    // The local catalog needs reference ids, but none of these commands retrieves a credential.
    std::fs::write(
        &registry,
        serde_json::to_vec(&json!({
            "version": 1, "pending_cleanup": [], "selected_projects": [],
            "servers": [
                binding(first, "http://127.0.0.1:10101", &[shared, first_only]),
                binding(second, "http://127.0.0.1:10102", &[shared]),
            ],
        }))
        .unwrap(),
    )
    .unwrap();
    let selected = || remote_json(home, &["selected-projects"]);
    let pair = |binding_id: &str, checkout_id: &str| json!({"binding_id": binding_id, "checkout_id": checkout_id});
    assert_eq!(selected(), json!([]));
    let initial = std::fs::read(&registry).unwrap();
    let refused = remote(home, &["select-project", second, first_only]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty());
    let error = String::from_utf8_lossy(&refused.stderr);
    assert!(
        error.contains("checkout is not confirmed on this server"),
        "{error}"
    );
    assert_eq!(std::fs::read(&registry).unwrap(), initial);
    assert_eq!(
        remote_json(home, &["select-project", first, first_only]),
        json!({"selected": true})
    );

    for binding in [first, second] {
        assert_eq!(
            remote_json(home, &["select-project", binding, shared]),
            json!({"selected": true})
        );
    }
    let two = std::fs::read(&registry).unwrap();
    assert_eq!(
        remote_json(home, &["select-project", first, shared]),
        json!({"selected": true})
    );
    assert_eq!(std::fs::read(&registry).unwrap(), two);
    assert_eq!(
        selected(),
        json!([
            pair(first, first_only),
            pair(first, shared),
            pair(second, shared)
        ])
    );

    assert_eq!(
        remote_json(home, &["unselect-project", first, shared]),
        json!({"selected": false})
    );
    assert_eq!(
        selected(),
        json!([pair(first, first_only), pair(second, shared)])
    );
}
