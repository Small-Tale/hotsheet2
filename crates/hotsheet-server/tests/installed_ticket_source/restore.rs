//! HS2-5P32MR: installed Restore keeps the native Trash transition and typed wrong-state error.

use std::fs;
use std::net::TcpListener;
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    SECRET, TITLE, TOKEN, collection::install_unary_probe, read_synthetic_request, respond,
    serve_read, stage_server, start_server,
};

const CONNECTION: &str = "legacy-gitlab";
const ISSUE: &str = "/projects/synthetic%2Fproject/issues/42";
const AUTH: (&str, &str) = ("private-token", TOKEN);

#[test]
fn hs2_5p32mr_installed_restore_preserves_prior_status_and_refusal() {
    let fixture = tempfile::tempdir().expect("isolated Restore fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION,"provider":"gitlab","locator":"synthetic/project",
        "settings":{
            "api_base":format!("http://{}",listener.local_addr().unwrap()),
            "credential":{"secret":"synthetic-server-key"}
        }
    }))
    .unwrap();
    ProviderConfigRegistry::for_store_in(&home, store.root())
        .unwrap()
        .save(&[connection])
        .unwrap();
    let fixture_http = std::thread::spawn(move || serve_restores(&listener));
    let (_running, url) = start_server(&server, store.root(), &home, root);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let post = |path: &str| {
        agent
            .post(&format!("{url}{path}"))
            .set("x-hotsheet-secret", SECRET)
    };
    let standalone = format!("/providers/{CONNECTION}/tickets/42/restore");
    let restore = |path: &str, status: &str| {
        let response = post(path).call().expect("restore a trash ticket");
        let ticket: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert_eq!(ticket["qualified_id"], format!("{CONNECTION}:42"));
        assert_eq!(ticket["title"], TITLE);
        assert_eq!(ticket["tags"], json!(["fixture"]));
        assert_eq!(ticket["status"], status);
        ticket
    };
    let refuse_active = || {
        let Err(ureq::Error::Status(409, response)) = post(&standalone).call() else {
            panic!("Restore must refuse a ticket already active");
        };
        let error: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains("found Started"),
            "{error}"
        );
        error
    };

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let native_refusal = refuse_active();
    let native = restore(&standalone, "started");
    assert!(!data.exists(), "unapproved package stays native");
    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "gitlab");
    let trust = TrustStore::new(&home);
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(restore(&standalone, "started"), native);
    assert!(data.is_dir(), "legacy package reached the feature check");
    fs::remove_dir(&data).unwrap();
    fs::rename(&installed, root.join("legacy-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(restore(&standalone, "started"), native);
    assert!(data.is_dir(), "approved package handled Restore");

    let project = root.join("checkout");
    fs::create_dir(&project).unwrap();
    let response = post("/checkouts")
        .set("content-type", "application/json")
        .send_string(&json!({
            "root":project,"alias":"restore-fixture",
            "sources":[{"connection_id":CONNECTION,"provider":"gitlab","locator":"synthetic/project"}]
        }).to_string())
        .expect("register linked checkout");
    let checkout: Value = serde_json::from_reader(response.into_reader()).unwrap();
    let checkout = checkout["id"].as_str().unwrap();
    let path = format!("/checkouts/{checkout}/tickets/{CONNECTION}:42/restore");
    assert_eq!(restore(&path, "completed")["store"], CONNECTION);
    assert_eq!(
        refuse_active(),
        native_refusal,
        "the exact typed refusal is preserved"
    );
    fixture_http
        .join()
        .expect("only intended provider requests");
}

fn serve_restores(listener: &TcpListener) {
    let ordinary = ["category:task", "fixture", "priority:high"];
    let started = [
        "category:task",
        "fixture",
        "priority:high",
        "status:started",
    ];
    let active = issue("opened", &started);
    serve_read(listener, ISSUE, &active, AUTH);
    for previous in ["started", "started", "started", "completed"] {
        let marker = format!("deleted-from:{previous}");
        let deleted = issue(
            "closed",
            &[
                "category:task",
                "fixture",
                "priority:high",
                "status:deleted",
                &marker,
            ],
        );
        serve_read(listener, ISSUE, &deleted, AUTH);
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, AUTH).unwrap();
        assert_eq!(request.method, "PUT");
        assert_eq!(request.path, ISSUE);
        let payload: Value = serde_json::from_slice(&request.body).unwrap();
        if previous == "started" {
            assert_eq!(
                payload,
                json!({"labels":started.join(","),"state_event":"reopen"})
            );
            respond(&mut stream, &active);
        } else {
            assert_eq!(payload, json!({"labels":ordinary.join(",")}));
            respond(&mut stream, &issue("closed", &ordinary));
        }
    }
    serve_read(listener, ISSUE, &active, AUTH);
}

fn issue(state: &str, labels: &[&str]) -> String {
    json!({
        "iid":42,"title":TITLE,"state":state,
        "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
        "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
        "labels":labels,"assignees":[]
    })
    .to_string()
}
