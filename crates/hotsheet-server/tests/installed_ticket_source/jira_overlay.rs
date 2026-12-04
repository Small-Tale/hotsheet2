//! HS2-5P32MR: the installed Jira source supplies remote reads to the host outbox overlay.

use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    JIRA_EMAIL, SECRET, TOKEN, collection::install_unary_probe, read_synthetic_request, respond,
    stage_server, start_server_with_outbox,
};

const CONNECTION: &str = "legacy-jira";
const NATIVE_ID: &str = "SYNTH-42";
const PENDING_TITLE: &str = "Synthetic pending query";
const OPERATION: &str = "synthetic-jira-overlay";

#[test]
fn hs2_5p32mr_installed_jira_reads_keep_the_host_outbox_overlay() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let (server, resources) = stage_server(root);
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").expect("synthetic Jira HTTP fixture");
    let address = listener.local_addr().unwrap();
    let row: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION, "provider":"jira", "locator":"SYNTH",
        "settings":{"base_url":format!("http://{address}"),"email":JIRA_EMAIL,
            "credential":{"secret":"synthetic-server-key"}}
    }))
    .expect("saved synthetic Jira connection");
    config.save(&[row]).expect("seed fixture registry");
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&requests);
    let (denied, denied_event) = mpsc::channel();
    let fixture_http = std::thread::spawn(move || serve_jira(listener, &seen, denied));

    let (first, url) = start_server_with_outbox(&server, store.root(), &home, root, true);
    let agent = crate::test_agent(Duration::from_secs(30));
    let checkout = root.join("checkout");
    fs::create_dir(&checkout).expect("isolate registered checkout");
    let registered = post(
        &agent,
        &url,
        "/checkouts",
        json!({
            "root":checkout,"alias":"jira-fixture",
            "sources":[{"connection_id":CONNECTION,"provider":"jira","locator":"SYNTH"}]
        }),
    );
    let checkout_id = registered["id"].as_str().expect("registered checkout id");
    let queue = post(
        &agent,
        &url,
        &format!("/providers/{CONNECTION}/tickets/queued"),
        json!({
            "operations":[{"operation_id":OPERATION,"native_id":NATIVE_ID,"patch":{"title":PENDING_TITLE}}]
        }),
    );
    assert_eq!(queue[0]["state"], "queued", "{queue}");
    assert_eq!(queue[0]["ticket"]["title"], PENDING_TITLE);
    denied_event
        .recv_timeout(Duration::from_secs(15))
        .expect("native dispatcher reaches the synthetic rate limit");

    let installed = resources.join("jira");
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("jira");
    let baseline = check_routes(&agent, &url, checkout_id, &requests);
    assert!(
        !data.exists(),
        "unapproved package leaves the overlay native"
    );
    let trust = TrustStore::new(&home);
    let current = root.join("current-jira");
    fs::rename(&installed, &current).expect("retain current Jira package");
    install_unary_probe(&installed, "jira");
    trust
        .approve("jira", &installed)
        .expect("approve legacy package");
    assert_eq!(check_routes(&agent, &url, checkout_id, &requests), baseline);
    assert!(
        data.is_dir(),
        "legacy package reached the scope and capability check"
    );
    fs::remove_dir_all(&data).expect("reset the synthetic process marker");
    fs::rename(&installed, root.join("legacy-jira")).expect("retire older package");
    fs::rename(&current, &installed).expect("restore current Jira package");
    trust
        .approve("jira", &installed)
        .expect("approve current package bytes");

    drop(first);
    let (_server, url) = start_server_with_outbox(&server, store.root(), &home, root, true);
    assert_eq!(check_routes(&agent, &url, checkout_id, &requests), baseline);
    assert!(
        data.is_dir(),
        "the approved runtime served the reopened outbox reads"
    );
    drop(TcpStream::connect(address).expect("stop the completed loopback fixture"));
    fixture_http
        .join()
        .expect("all provider reads stayed within the fixture contract");
}

fn check_routes(
    agent: &ureq::Agent,
    url: &str,
    checkout_id: &str,
    requests: &AtomicUsize,
) -> [Value; 4] {
    let qualified = format!("{CONNECTION}:{NATIVE_ID}");
    let read = |path: &str, query: &[(&str, &str)]| -> Value {
        let before = requests.load(Ordering::SeqCst);
        let mut request = agent
            .get(&format!("{url}{path}"))
            .header("x-hotsheet-secret", SECRET);
        for (key, value) in query {
            request = request.query(key, value);
        }
        let response = request.call().expect("authenticated overlay read");
        let value =
            serde_json::from_reader(response.into_body().into_reader()).expect("overlay JSON");
        assert!(
            requests.load(Ordering::SeqCst) > before,
            "{path} consulted synthetic Jira"
        );
        value
    };
    let detail = read(&format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}"), &[]);
    for alias in [NATIVE_ID.to_ascii_lowercase(), "FORMER-7".to_owned()] {
        let aliased_detail = read(&format!("/providers/{CONNECTION}/tickets/{alias}"), &[]);
        assert_eq!(
            aliased_detail["qualified_id"], qualified,
            "{aliased_detail}"
        );
        assert_eq!(aliased_detail["title"], PENDING_TITLE);
        assert_eq!(aliased_detail["pending_operation_ids"], json!([OPERATION]));
    }
    let list = read(
        &format!("/providers/{CONNECTION}/tickets"),
        &[("limit", "1"), ("text", PENDING_TITLE), ("sort", "title")],
    );
    assert_eq!(list.as_array().expect("collection rows").len(), 1, "{list}");
    let project_ticket = read(
        &format!("/checkouts/{checkout_id}/tickets/{qualified}"),
        &[],
    );
    let page = read(
        &format!("/checkouts/{checkout_id}/tickets"),
        &[
            ("page_size", "1"),
            ("counts", "false"),
            ("text", PENDING_TITLE),
            ("sort", "title"),
        ],
    );
    assert_eq!(
        page["items"].as_array().expect("checkout page rows").len(),
        1,
        "{page}"
    );
    assert!(page.get("source_errors").is_none(), "{page}");
    assert!(page.get("next_cursor").is_none(), "{page}");
    [
        detail,
        list[0].clone(),
        project_ticket,
        page["items"][0].clone(),
    ]
    .map(|ticket| {
        assert_eq!(ticket["qualified_id"], qualified, "{ticket}");
        assert_eq!(ticket["title"], PENDING_TITLE);
        assert_eq!(ticket["pending_operation_ids"], json!([OPERATION]));
        json!({
            "qualified_id":ticket["qualified_id"],
            "title":ticket["title"],
            "pending_operation_ids":ticket["pending_operation_ids"],
            "concurrency_token":ticket["concurrency_token"],
        })
    })
}

fn post(agent: &ureq::Agent, url: &str, path: &str, body: Value) -> Value {
    let response = agent
        .post(&format!("{url}{path}"))
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .send(&body.to_string())
        .expect("authenticated setup mutation");
    serde_json::from_reader(response.into_body().into_reader()).expect("setup response JSON")
}

fn serve_jira(listener: TcpListener, requests: &AtomicUsize, denied: mpsc::Sender<()>) {
    let credential = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
    let issue = json!({"key":NATIVE_ID, "fields":{
        "summary":"Synced title","status":{"statusCategory":{"key":"new"}},
        "issuetype":{"name":"Task"},"labels":[],
        "created":"2026-01-01T00:00:00Z","updated":"2026-01-01T00:01:00Z"
    }});
    let issue_path = format!("/rest/api/3/issue/{NATIVE_ID}");
    let comment_path = format!("{issue_path}/comment");
    let issue = issue.to_string();
    loop {
        let (mut stream, _) = listener
            .accept()
            .expect("accept synthetic provider request");
        let Some(request) = read_synthetic_request(&stream, ("authorization", &credential)) else {
            break;
        };
        let body = match (request.method.as_str(), request.path.as_str()) {
            ("GET", path) if path.eq_ignore_ascii_case(&issue_path) => &issue,
            ("GET", "/rest/api/3/issue/FORMER-7") => &issue,
            ("GET", path) if path.eq_ignore_ascii_case(&comment_path) => {
                r#"{"total":0,"comments":[]}"#
            }
            ("GET", "/rest/api/3/issue/FORMER-7/comment") => r#"{"total":0,"comments":[]}"#,
            ("POST", "/rest/api/3/search/jql") => r#"{"issues":[],"isLast":true}"#,
            ("PUT", path) if path == issue_path => {
                // The host's ordinary dispatcher retries later. Keep the real
                // pending projection test isolated from remote acknowledgement.
                stream.write_all(
                    b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 3600\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                ).expect("report synthetic rate limit");
                let _ = denied.send(());
                continue;
            }
            _ => panic!(
                "unexpected synthetic Jira request {} {}",
                request.method, request.path
            ),
        };
        requests.fetch_add(1, Ordering::SeqCst);
        respond(&mut stream, body);
    }
}
