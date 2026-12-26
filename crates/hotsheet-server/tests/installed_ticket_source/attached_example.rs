//! HS2-WTHN4K: a relocated host uses an installed SDK source only through its linked checkout.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};

use super::{SECRET, stage_server, start_server, workspace_bin};

const PACKAGE: &str = "example-ticket-source";
const LOCATOR: &str = "memory://sample";
const NATIVE_ID: &str = "SAMPLE-1";

#[test]
fn hs2_wthn4k_installed_sdk_example_tracks_checkout_enable_and_approval() {
    let fixture = tempfile::tempdir().expect("isolated package, home and checkout");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary ticket store");
    let (binary, _) = stage_server(root);
    let sample = root.join(PACKAGE);
    stage_sample(&sample);
    let (server, url) = start_server(&binary, store.root(), &home, root);
    let agent = crate::test_agent(Duration::from_secs(30));
    let checkout = register(&agent, &url, root, "linked");
    let other = register(&agent, &url, root, "other");
    let run = |args: &[&str]| cli(store.root(), &home, args);
    let sample_path = sample.to_str().expect("synthetic package path");
    let attach = || {
        success(run(&[
            "provider-attach-plugin",
            PACKAGE,
            LOCATOR,
            "--checkout",
            &checkout,
            "--json",
        ]))
    };
    success(run(&["plugin", "install", sample_path, "--yes"]));
    let attached: Value = serde_json::from_str(&attach()).expect("connection JSON");
    let id = attached["connection_id"]
        .as_str()
        .expect("stable connection id");
    assert_eq!(attached["disabled"], true);
    assert_eq!(serde_json::from_str::<Value>(&attach()).unwrap(), attached);

    let marker = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join(PACKAGE);
    let get = |checkout: &str| run(&["provider-get", id, NATIVE_ID, "--checkout", checkout]);
    refusal(get(&checkout), "disabled");
    assert!(
        page(&agent, &url, &checkout)["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!marker.exists(), "disabled reads cannot launch the package");

    success(run(&["provider-enable", id]));
    refusal(get(&other), "was not found");
    refusal(run(&["provider-get", id, NATIVE_ID]), "require a checkout");
    assert!(
        !marker.exists(),
        "missing or unrelated checkout scope cannot launch the package"
    );
    let qualified_id = format!("{id}:{NATIVE_ID}");
    assert!(matches!(
        detail_request(&agent, &url, &other, &qualified_id).call(),
        Err(ureq::Error::StatusCode(404))
    ));
    assert!(
        !marker.exists(),
        "HTTP detail refuses the wrong checkout before launch"
    );
    assert!(matches!(
        agent
            .get(&format!("{url}/providers/{id}/tickets/{NATIVE_ID}"))
            .header("x-hotsheet-secret", SECRET)
            .call(),
        Err(ureq::Error::StatusCode(409))
    ));
    assert!(
        !marker.exists(),
        "unscoped HTTP routes cannot launch an installed package"
    );
    let ticket: Value = serde_json::from_str(&success(get(&checkout))).expect("sample ticket");
    assert_eq!(ticket["qualified_id"], format!("{id}:{NATIVE_ID}"));
    assert!(
        marker.is_dir(),
        "scoped CLI read launches the real sample process"
    );

    drop(server);
    let (_server, url) = start_server(&binary, store.root(), &home, root);
    // HS2-PECPT1: the restarted server's supervisor, not a recreated data directory, shows
    // which reads launch its provider. Windows cannot remove a live provider's working
    // directory, and the CLI read's own provider may still be exiting.
    assert_eq!(
        attached_running(&agent, &url),
        0,
        "a restarted server launches nothing before a read"
    );
    let response = detail_request(&agent, &url, &checkout, &qualified_id)
        .call()
        .expect("qualified checkout detail after restart");
    let details: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
    assert_eq!(details["qualified_id"], qualified_id, "{details}");
    assert_eq!(details["store"], id, "{details}");
    let restored = page(&agent, &url, &checkout);
    assert_eq!(restored["items"].as_array().unwrap().len(), 1, "{restored}");
    assert_eq!(
        restored["items"][0]["qualified_id"],
        format!("{id}:{NATIVE_ID}")
    );
    assert_eq!(restored["counts"]["total"], 1);
    assert!(restored.get("source_errors").is_none(), "{restored}");
    assert_eq!(
        attached_running(&agent, &url),
        1,
        "reopened checkout launches the approved package"
    );
    // Revoking the approval makes the server's next read retire its provider and wait
    // for it to exit, so the marker can be reset on every platform.
    let trust = TrustStore::new(&home);
    trust.revoke(PACKAGE).expect("revoke sample approval");
    let revoked = page(&agent, &url, &checkout);
    assert!(revoked["items"].as_array().unwrap().is_empty(), "{revoked}");
    assert_eq!(
        attached_running(&agent, &url),
        0,
        "a revoked approval ends the server's provider"
    );
    success(run(&["plugin", "trust", PACKAGE, "--yes"]));
    fs::remove_dir_all(&marker).expect("reset isolated process marker");

    success(run(&["provider-disable", id]));
    refusal(get(&checkout), "disabled");
    let disabled = page(&agent, &url, &checkout);
    assert!(disabled["items"].as_array().unwrap().is_empty());
    assert!(disabled.get("source_errors").is_none());
    assert!(
        !marker.exists(),
        "a disabled source remains hidden and silent"
    );
    success(run(&["provider-enable", id]));

    trust.revoke(PACKAGE).expect("revoke sample approval");
    refusal(get(&checkout), "not trusted");
    assert!(
        !marker.exists(),
        "revoked approval must refuse before launch"
    );
    success(run(&["plugin", "trust", PACKAGE, "--yes"]));

    let extra = home.join("plugins").join(PACKAGE).join("changed-file");
    fs::write(&extra, "synthetic replacement content").expect("change approved digest");
    refusal(get(&checkout), "changed");
    success(run(&["plugin", "trust", PACKAGE, "--yes"]));
    refusal(get(&checkout), "changed");
    assert!(
        !marker.exists(),
        "a newly approved revision cannot retarget a saved binding"
    );
    fs::remove_file(extra).expect("restore isolated sample bytes");
    success(run(&["plugin", "trust", PACKAGE, "--yes"]));

    success(run(&["plugin", "remove", PACKAGE]));
    refusal(get(&checkout), "installed");
    let missing = page(&agent, &url, &checkout);
    assert!(missing["items"].as_array().unwrap().is_empty());
    assert_eq!(missing["source_errors"].as_array().unwrap().len(), 1);
    assert!(
        !marker.exists(),
        "missing package must refuse before launch"
    );
    success(run(&["plugin", "install", sample_path, "--yes"]));
    success(run(&["provider-remove", id, "--json"]));
    success(run(&["provider-remove", id, "--json"]));
    refusal(get(&checkout), "was not found");
    let detached = page(&agent, &url, &checkout);
    assert!(detached["items"].as_array().unwrap().is_empty());
    assert!(detached.get("source_errors").is_none());
    assert!(
        !marker.exists(),
        "detached source must refuse before launch"
    );
}

pub(super) fn stage_sample(package: &Path) {
    fs::create_dir(package).expect("create sample source directory");
    let executable = workspace_bin::path("hs-example-ticket-source");
    super::stage_bin::stage(&executable, &package.join(executable.file_name().unwrap()))
        .expect("stage SDK example executable");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hotsheet-ticket-source-sdk/example/manifest.toml");
    fs::copy(manifest, package.join("manifest.toml")).expect("stage SDK example manifest");
}

pub(super) fn cli(store: &Path, home: &Path, arguments: &[&str]) -> Output {
    Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("-C")
        .arg(store)
        .args(arguments)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_CACHE_DIR", home.join("cache"))
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .output()
        .expect("run isolated hotsheet-cli")
}

pub(super) fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("CLI UTF-8")
}

pub(super) fn refusal(output: Output, detail: &str) {
    assert!(
        !output.status.success(),
        "scoped operation should be refused"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(detail),
        "expected {detail:?}, got {stderr:?}"
    );
}

pub(super) fn register(agent: &ureq::Agent, url: &str, root: &Path, alias: &str) -> String {
    let checkout = root.join(alias);
    fs::create_dir(&checkout).expect("synthetic checkout path");
    let response = agent
        .post(&format!("{url}/checkouts"))
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .send(&json!({"root": checkout, "alias": alias}).to_string())
        .expect("register checkout");
    let value: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
    value["id"].as_str().expect("checkout id").to_owned()
}

pub(super) fn detail_request(
    agent: &ureq::Agent,
    url: &str,
    checkout: &str,
    qualified_id: &str,
) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    agent
        .get(&format!(
            "{url}/checkouts/{checkout}/tickets/{qualified_id}"
        ))
        .header("x-hotsheet-secret", SECRET)
}

/// How many checkout revisions of the sample package the server's supervisor runs.
fn attached_running(agent: &ureq::Agent, url: &str) -> usize {
    let response = agent
        .get(&format!("{url}/plugins"))
        .header("x-hotsheet-secret", SECRET)
        .call()
        .expect("read plugin status");
    let plugins: Value =
        serde_json::from_reader(response.into_body().into_reader()).expect("plugin list JSON");
    let sample = plugins["plugins"]
        .as_array()
        .expect("plugin rows")
        .iter()
        .find(|plugin| plugin["id"] == PACKAGE)
        .unwrap_or_else(|| panic!("the sample package is listed: {plugins}"));
    sample["attached"]
        .as_array()
        .expect("attached revisions")
        .iter()
        .filter(|revision| revision["status"]["state"] == "running")
        .count()
}

fn page(agent: &ureq::Agent, url: &str, checkout: &str) -> Value {
    let response = agent
        .get(&format!("{url}/checkouts/{checkout}/tickets?page_size=1"))
        .header("x-hotsheet-secret", SECRET)
        .call()
        .expect("read checkout");
    serde_json::from_reader(response.into_body().into_reader()).expect("checkout page JSON")
}
