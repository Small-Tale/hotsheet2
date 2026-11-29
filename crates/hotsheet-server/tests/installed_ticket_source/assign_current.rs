//! HS2-5P32MR: an approved source can assign its credential user without replacing assignees.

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
fn hs2_5p32mr_installed_gitlab_assigns_credential_user_once() {
    let fixture = tempfile::tempdir().expect("isolated current-user assignment");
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
    let fixture_http = std::thread::spawn(move || serve_current_user_assignments(&listener));
    let (_running, url) = start_server(&server, store.root(), &home, root);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let request = || {
        agent
            .post(&format!(
                "{url}/providers/{CONNECTION}/tickets/42/assign-current"
            ))
            .set("x-hotsheet-secret", SECRET)
    };
    let ticket = || {
        let response = request().call().expect("provider assignment succeeds");
        let ticket: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert_eq!(ticket["qualified_id"], format!("{CONNECTION}:42"));
        assert_eq!(ticket["title"], TITLE);
        assert_eq!(ticket["assignees"], json!(["existing", "credential-user"]));
        ticket
    };

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let native = ticket();
    assert!(!data.exists(), "unapproved package stays native");
    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "gitlab");
    let trust = TrustStore::new(&home);
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(ticket(), native, "legacy package keeps native assignment");
    assert!(data.is_dir(), "legacy package reached capability check");
    fs::remove_dir(&data).unwrap();
    fs::rename(&installed, root.join("legacy-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(ticket(), native, "approved package keeps native result");
    assert!(data.is_dir(), "approved package handled assignment");
    assert_eq!(
        ticket(),
        native,
        "already assigned returns without a second write"
    );

    let Err(ureq::Error::Status(409, response)) = request().call() else {
        panic!("a roster missing numeric IDs must be refused");
    };
    let error: Value = serde_json::from_reader(response.into_reader()).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("complete numeric assignee ids"),
        "{error}"
    );
    fixture_http
        .join()
        .expect("the exact expected assignment exchanges");
}

fn serve_current_user_assignments(listener: &TcpListener) {
    let before = gitlab_issue(json!([{"id":7,"username":"existing"}]));
    let after = gitlab_issue(json!([
        {"id":7,"username":"existing"}, {"id":17,"username":"credential-user"}
    ]));
    for _ in 0..3 {
        serve_read(listener, "/user", r#"{"id":17}"#, AUTH);
        serve_read(listener, ISSUE, &before, AUTH);
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, AUTH).unwrap();
        assert_eq!(request.method, "PUT");
        assert_eq!(request.path, ISSUE);
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body, json!({"assignee_ids":[7,17]}));
        respond(&mut stream, &after);
    }

    serve_read(listener, "/user", r#"{"id":17}"#, AUTH);
    serve_read(listener, ISSUE, &after, AUTH);
    serve_read(listener, ISSUE, &after, AUTH);
    serve_read(listener, &format!("{ISSUE}/notes"), "[]", AUTH);
    serve_read(listener, "/user", r#"{"id":17}"#, AUTH);
    serve_read(
        listener,
        ISSUE,
        &gitlab_issue(json!([{"username":"existing"}])),
        AUTH,
    );
}

fn gitlab_issue(assignees: Value) -> String {
    json!({
        "iid":42,"title":TITLE,"state":"opened",
        "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
        "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
        "labels":[],"assignees":assignees
    })
    .to_string()
}
