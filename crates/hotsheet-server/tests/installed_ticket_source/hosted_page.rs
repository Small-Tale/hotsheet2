//! HS2-5P32MR: a hosted target list keeps its provider cursor across package approvals.

use std::{fs, io::Write, net::TcpListener, sync::mpsc, time::Duration};

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    AnswerStatus, GITLAB_AUTH, GITLAB_COLLECTION, SECRET, collection::install_unary_probe,
    json_body, read_synthetic_request, refused, register_gitlab_checkout,
    serve_startup_gitlab_trash_scan, stage_server, start_server, test_agent,
};

const CONNECTION: &str = "hosted-page-gitlab";

#[test]
fn hs2_5p32mr_hosted_list_keeps_its_cursor_across_package_approvals() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let (binary, resources) = stage_server(root);
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id": CONNECTION,
        "provider": "gitlab",
        "locator": "synthetic/project",
        "settings": {
            "api_base": format!("http://{}", listener.local_addr().unwrap()),
            "credential": {"secret":"synthetic-server-key"}
        }
    }))
    .unwrap();
    config.save(&[connection]).unwrap();
    let checkout = register_gitlab_checkout(&home, root, &config, CONNECTION);
    let (startup_seen, wait_for_startup) = mpsc::channel();
    let upstream = std::thread::spawn(move || {
        serve_startup_gitlab_trash_scan(&listener, startup_seen);
        let first = issue(42, "Matched first", "opened");
        let second = issue(43, "Matched second", "opened");
        let closed = issue(44, "Matched closed", "closed");
        serve_page(&listener, "1", "2", std::slice::from_ref(&first));
        serve_page(&listener, "2", "3", std::slice::from_ref(&second));
        serve_page(&listener, "9", "", &[first, second.clone()]);
        serve_page(&listener, "3", "", &[closed]);
        serve_page(&listener, "2", "3", &[second]);
    });
    let (_server, url) = start_server(&binary, store.root(), &home, root);
    wait_for_startup
        .recv_timeout(Duration::from_secs(30))
        .expect("observe unapproved startup Trash scan");
    let agent = test_agent(Duration::from_secs(30));
    let list = |cursor: Option<&str>| {
        let cursor = cursor.map_or_else(String::new, |value| format!("&cursor={value}"));
        agent
            .get(&format!(
                "{url}/checkouts/{checkout}/target-tickets/list?connection_id={CONNECTION}&text=matched&limit=1{cursor}"
            ))
            .header("x-hotsheet-secret", SECRET)
            .answer_status()
            .call()
    };
    let get = |cursor| {
        let response = list(cursor).unwrap();
        assert_eq!(response.status(), 200);
        json_body(response)
    };

    let package = resources.join("gitlab");
    let trust = TrustStore::new(&home);
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let first = get(None);
    assert_eq!(first["tickets"].as_array().unwrap().len(), 1);
    assert_eq!(first["tickets"][0]["native_id"], "42");
    assert_eq!(first["next_cursor"], "2");
    assert!(!data.exists(), "unapproved page stays native");

    trust.approve("gitlab", &package).unwrap();
    let second = get(first["next_cursor"].as_str());
    assert_eq!(second["tickets"].as_array().unwrap().len(), 1);
    assert_eq!(second["tickets"][0]["native_id"], "43");
    assert_eq!(second["next_cursor"], "3");
    assert!(data.is_dir(), "approved hosted page launches its package");
    assert_eq!(
        refused(list(Some("bad")), 400, "invalid approved page cursor")["code"],
        "target_request_invalid"
    );
    assert_eq!(
        refused(
            list(Some("9")),
            502,
            "approved package exceeded the row bound"
        )["code"],
        "target_operation_failed"
    );

    assert!(trust.revoke("gitlab").unwrap());
    let last = get(second["next_cursor"].as_str());
    assert_eq!(last["tickets"], json!([]));
    assert!(last.get("next_cursor").is_none());
    fs::rename(&package, root.join("current-gitlab")).unwrap();
    install_unary_probe(&package, "gitlab");
    trust.approve("gitlab", &package).unwrap();
    assert_eq!(get(first["next_cursor"].as_str()), second);
    upstream.join().expect("synthetic provider exchanges");
}

fn issue(id: u32, title: &str, state: &str) -> Value {
    json!({
        "iid": id, "title": title, "state": state,
        "web_url": "https://gitlab.example.invalid/synthetic/project/-/issues",
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:01:00Z",
        "labels": [], "assignees": []
    })
}

fn serve_page(listener: &TcpListener, page: &str, next: &str, issues: &[Value]) {
    let (mut stream, _) = listener.accept().unwrap();
    let request = read_synthetic_request(&stream, GITLAB_AUTH).unwrap();
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, GITLAB_COLLECTION);
    let mut fields = request.query.split('&');
    assert!(fields.clone().any(|field| field == "per_page=1"));
    let requested_page = format!("page={page}");
    assert!(fields.any(|field| field == requested_page));
    let body = json!(issues).to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nX-Next-Page: {next}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}
