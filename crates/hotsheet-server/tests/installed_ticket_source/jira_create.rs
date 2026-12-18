//! HS2-5P32MR: installed Jira creates immediately even while write-behind is enabled.

use std::io::Write;
use std::net::TcpListener;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use crate::AnswerStatus as _;

use super::{
    JIRA_EMAIL, SECRET, TOKEN, read_synthetic_request, respond_with_status, serve_read,
    stage_server, start_server_with_outbox,
};

const CONNECTION: &str = "legacy-jira";
const NATIVE_ID: &str = "SYNTH-43";
const TITLE: &str = "Synthetic Jira creation";
const DETAILS: &str = "Synthetic Jira issue body";
const CREATE_PATH: &str = "/rest/api/3/issue";
const DETAIL_PATH: &str = "/rest/api/3/issue/SYNTH-43";
const FAILED_DETAIL_PATH: &str = "/rest/api/3/issue/SYNTH-44";

#[test]
fn hs2_5p32mr_installed_jira_creates_immediately_and_returns_failed_readback() {
    let fixture = tempfile::tempdir().expect("isolated server, store and package");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let (server, resources) = stage_server(root);
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").expect("synthetic Jira HTTP");
    let address = listener.local_addr().unwrap();
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION, "provider":"jira", "locator":"SYNTH",
        "settings":{"base_url":format!("http://{address}"),"email":JIRA_EMAIL,
            "credential":{"secret":"synthetic-server-key"}}
    }))
    .expect("saved synthetic Jira connection");
    config.save(&[connection]).expect("seed provider registry");
    TrustStore::new(&home)
        .approve("jira", &resources.join("jira"))
        .expect("approve exact current Jira package");
    let fixture_http = std::thread::spawn(move || serve_creates(&listener));

    let (_running, url) = start_server_with_outbox(&server, store.root(), &home, root, true);
    let agent = crate::test_agent(Duration::from_secs(30));
    let request = || {
        agent
            .post(&format!("{url}/providers/{CONNECTION}/tickets"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
    };
    let draft = json!({
        "title":TITLE,"details":DETAILS,"category":"Task","priority":"high","tags":["fixture"]
    })
    .to_string();
    let response = request().send(&draft).expect("immediate Jira create");
    assert_eq!(response.status(), 201);
    let created: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
    assert_eq!(created["qualified_id"], format!("{CONNECTION}:{NATIVE_ID}"));
    assert_eq!(created["title"], TITLE);
    assert_eq!(created["details"], DETAILS);
    assert_eq!(created["priority"], "high");
    assert_eq!(created["tags"], json!(["fixture"]));
    assert!(
        home.join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
            .join("jira")
            .is_dir(),
        "the approved package handled the immediate request"
    );

    let (error, retry_after) = crate::rate_limited(
        request().answer_status().send(&draft),
        "an accepted creation with a failed readback should report its error",
    );
    assert_eq!(retry_after.as_deref(), Some("23"));
    assert_eq!(error["code"], "provider_rate_limited");
    let message = error["error"].as_str().unwrap();
    assert!(message.contains("rate limited"), "{error}");
    assert!(message.contains("23s"), "{error}");
    fixture_http.join().expect("ordered Jira fixture requests");
}

/// HS2-3B895S: the installed Jira package refuses a Backlog or Started create through the
/// real route with a clear conflict, before it opens any connection to Jira.
#[test]
fn hs2_3b895s_installed_jira_refuses_unrepresentable_initial_status() {
    let fixture = tempfile::tempdir().expect("isolated server, store and package");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let (server, resources) = stage_server(root);
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    // A closed port: any request to Jira would surface as unavailable, not as this refusal.
    let address = TcpListener::bind("127.0.0.1:0")
        .expect("reserve a port")
        .local_addr()
        .unwrap();
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION, "provider":"jira", "locator":"SYNTH",
        "settings":{"base_url":format!("http://{address}"),"email":JIRA_EMAIL,
            "credential":{"secret":"synthetic-server-key"}}
    }))
    .expect("saved synthetic Jira connection");
    config.save(&[connection]).expect("seed provider registry");
    TrustStore::new(&home)
        .approve("jira", &resources.join("jira"))
        .expect("approve exact current Jira package");

    let (_running, url) = start_server_with_outbox(&server, store.root(), &home, root, true);
    let agent = crate::test_agent(Duration::from_secs(30));
    for status in ["backlog", "started"] {
        let response = agent
            .post(&format!("{url}/providers/{CONNECTION}/tickets"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .answer_status()
            .send(&json!({"title":TITLE,"category":"Task","status":status}).to_string())
            .expect("refused Jira create");
        assert_eq!(response.status(), 409, "{status}");
        let error: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
        let message = error["error"].as_str().unwrap();
        assert!(
            message.contains("initial workflow status"),
            "{status}: {error}"
        );
        assert_ne!(error["code"], "provider_unavailable", "{status}: {error}");
    }
}

fn details_adf() -> Value {
    json!({"type":"doc","version":1,"content":[{"type":"paragraph",
           "content":[{"type":"text","text":DETAILS}]}]})
}

fn serve_creates(listener: &TcpListener) {
    let basic = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
    let auth = ("authorization", basic.as_str());
    let issue = json!({"key":NATIVE_ID, "fields":{
        "summary":TITLE,"description":details_adf(),"status":{"statusCategory":{"key":"new"}},
        "issuetype":{"name":"Task"},"priority":{"name":"High"},"labels":["fixture"],
        "created":"2026-01-01T00:00:00Z","updated":"2026-01-01T00:01:00Z"
    }})
    .to_string();
    serve_create(listener, auth, NATIVE_ID);
    serve_read(listener, DETAIL_PATH, &issue, auth);
    serve_read(
        listener,
        &format!("{DETAIL_PATH}/comment"),
        r#"{"total":0,"comments":[]}"#,
        auth,
    );
    serve_create(listener, auth, "SYNTH-44");
    let (mut stream, _) = listener.accept().expect("receive the second Jira readback");
    let request = read_synthetic_request(&stream, auth).expect("read Jira request");
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, FAILED_DETAIL_PATH);
    stream
        .write_all(
            b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 23\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .expect("rate limit the readback after the accepted creation");
    // Dropping the listener here makes a second mutation fail rather than hide the typed error.
}

fn serve_create(listener: &TcpListener, auth: (&str, &str), native_id: &str) {
    let (mut stream, _) = listener.accept().expect("receive a Jira create");
    let request = read_synthetic_request(&stream, auth).expect("read Jira request");
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, CREATE_PATH);
    let draft: Value = serde_json::from_slice(&request.body).expect("Jira create JSON");
    assert_eq!(
        draft["fields"],
        json!({
            "project":{"key":"SYNTH"},"summary":TITLE,"description":details_adf(),
            "issuetype":{"name":"Task"},"priority":{"name":"High"},"labels":["fixture"]
        })
    );
    respond_with_status(
        &mut stream,
        "201 Created",
        &json!({"key":native_id}).to_string(),
    );
}
