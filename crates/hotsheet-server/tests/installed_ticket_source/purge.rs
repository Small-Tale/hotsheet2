//! HS2-5P32MR: installed Empty Trash retains the native report and guards each deletion.

use std::fs;
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    GITLAB_AUTH, GITLAB_COLLECTION, SECRET, TITLE, collection::install_unary_probe,
    read_synthetic_request, register_gitlab_checkout, respond_with_status, serve_read,
    serve_startup_gitlab_trash_scan, stage_server, start_server,
};

#[path = "retention.rs"]
mod retention;

const CONNECTION: &str = "legacy-gitlab";

#[test]
fn hs2_5p32mr_installed_empty_trash_preserves_refusal_race_and_rate_limit() {
    let fixture = tempfile::tempdir().expect("isolated Empty Trash fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut connection: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION,"provider":"gitlab","locator":"synthetic/project",
        "settings":{
            "api_base":format!("http://{}",listener.local_addr().unwrap()),
            "credential":{"secret":"synthetic-server-key"}
        }
    }))
    .unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    config.save(std::slice::from_ref(&connection)).unwrap();
    let checkout = register_gitlab_checkout(&home, root, &config, CONNECTION);
    let (scan_ready, startup_scan) = mpsc::channel();
    let fixture_http = std::thread::spawn(move || {
        serve_startup_gitlab_trash_scan(&listener, scan_ready);
        for _ in 0..3 {
            serve_purge_cases(&listener);
        }
    });
    let (_running, url) = start_server(&server, store.root(), &home, root);
    startup_scan
        .recv_timeout(Duration::from_secs(60))
        .expect("finish the startup Trash query");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let empty = || {
        let response = agent
            .post(&format!("{url}/checkouts/{checkout}/trash/empty"))
            .set("x-hotsheet-secret", SECRET)
            .call()
            .expect("empty fixture Trash");
        serde_json::from_reader::<_, Value>(response.into_reader()).unwrap()
    };
    let no_trash = json!({"purged":0,"tickets":[],"retained":[],"unavailable":[]});
    let repeated = || [empty(), empty(), empty()];
    let [purge, limited, again] = repeated();
    assert_eq!(purge["purged"], 1);
    assert_eq!(purge["tickets"], json!(["synthetic/project#44"]));
    assert_eq!(purge["unavailable"], json!([]));
    let retained = purge["retained"].as_array().expect("retained report");
    assert_eq!(retained.len(), 2);
    assert_eq!(retained[0]["qualified_id"], format!("{CONNECTION}:42"));
    assert_eq!(retained[0]["slug"], "synthetic/project#42");
    assert!(
        retained[0]["message"]
            .as_str()
            .unwrap()
            .contains("403 Forbidden")
    );
    assert_eq!(retained[1]["qualified_id"], format!("{CONNECTION}:43"));
    assert!(retained[1]["message"].as_str().unwrap().contains("Trash"));
    assert_eq!(limited["purged"], 0);
    assert_eq!(limited["unavailable"], json!([]));
    let retained = limited["retained"].as_array().expect("rate-limited report");
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0]["qualified_id"], format!("{CONNECTION}:42"));
    assert!(retained[0]["message"].as_str().unwrap().contains("rate"));
    assert_eq!(again, no_trash);
    let native = [purge, limited, again];

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    assert!(!data.exists(), "unapproved package stays native");
    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "gitlab");
    let trust = TrustStore::new(&home);
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(
        repeated(),
        native,
        "older package falls back before deletion"
    );
    assert!(data.is_dir(), "older package reached the feature check");
    fs::remove_dir(&data).unwrap();
    fs::rename(&installed, root.join("legacy-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(
        repeated(),
        native,
        "current package preserves the native report"
    );
    assert!(data.is_dir(), "approved current package was opened");
    fixture_http
        .join()
        .expect("only intended provider requests");

    connection.disabled = true;
    config.save(&[connection]).unwrap();
    assert_eq!(
        empty(),
        no_trash,
        "disabled provider is skipped before contact"
    );
}

fn serve_purge_cases(listener: &TcpListener) {
    serve_read(
        listener,
        GITLAB_COLLECTION,
        &json!([
            issue(42, true),
            issue(43, true),
            issue(44, true),
            issue(45, false)
        ])
        .to_string(),
        GITLAB_AUTH,
    );
    serve_read(
        listener,
        &issue_path(42),
        &issue(42, true).to_string(),
        GITLAB_AUTH,
    );
    serve_delete(
        listener,
        42,
        "403 Forbidden",
        r#"{"message":"403 Forbidden"}"#,
    );
    serve_read(
        listener,
        &issue_path(43),
        &issue(43, false).to_string(),
        GITLAB_AUTH,
    );
    serve_read(
        listener,
        &issue_path(44),
        &issue(44, true).to_string(),
        GITLAB_AUTH,
    );
    serve_delete(listener, 44, "204 No Content", "");

    serve_read(
        listener,
        GITLAB_COLLECTION,
        &json!([issue(42, true), issue(46, true)]).to_string(),
        GITLAB_AUTH,
    );
    serve_read(
        listener,
        &issue_path(42),
        &issue(42, true).to_string(),
        GITLAB_AUTH,
    );
    serve_delete(
        listener,
        42,
        "429 Too Many Requests",
        r#"{"message":"try later"}"#,
    );
    serve_read(listener, GITLAB_COLLECTION, "[]", GITLAB_AUTH);
}

fn serve_delete(listener: &TcpListener, id: u32, status: &str, body: &str) {
    let (mut stream, _) = listener.accept().expect("receive fixture deletion");
    let request = read_synthetic_request(&stream, GITLAB_AUTH).unwrap();
    assert_eq!(request.path, issue_path(id));
    assert_eq!(request.method, "DELETE");
    assert!(request.body.is_empty());
    respond_with_status(&mut stream, status, body);
}

fn issue_path(id: u32) -> String {
    format!("{GITLAB_COLLECTION}/{id}")
}

fn issue(id: u32, deleted: bool) -> Value {
    let (state, labels) = if deleted {
        (
            "closed",
            vec!["category:task", "status:deleted", "deleted-from:started"],
        )
    } else {
        ("opened", vec!["category:task", "status:started"])
    };
    json!({
        "iid":id,"title":TITLE,"state":state,"labels":labels,"assignees":[],
        "web_url":format!("https://gitlab.example.invalid/synthetic/project/-/issues/{id}"),
        "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z"
    })
}
