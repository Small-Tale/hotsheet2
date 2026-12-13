//! HS2-5P32MR: approval preserves recovery of a qualified ticket by operation id.

use std::{fs, io::Write, net::TcpListener, sync::mpsc, time::Duration};

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::json;

use super::{
    AnswerStatus, GITLAB_AUTH, GITLAB_COLLECTION, SECRET, collection::install_unary_probe,
    json_body, read_synthetic_request, refused, register_gitlab_checkout, respond,
    serve_startup_gitlab_trash_scan, stage_server, start_server, test_agent,
};

const CONNECTION: &str = "hosted-operation-gitlab";
const OPERATION: &str = "synthetic-lost-create-answer";
const ORIGINAL_TICKET: &str = "synthetic-planner:12";

#[test]
fn hs2_5p32mr_hosted_operation_lookup_preserves_the_original_provenance() {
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
        let reference = json!({"operation":OPERATION, "source":ORIGINAL_TICKET});
        let issues = json!([{
            "iid":42, "title":"Synthetic recovered issue", "state":"opened",
            "description": format!("Synthetic issue\n\n<!-- hotsheet-transfer {reference} -->"),
            "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:01:00Z",
            "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
            "labels":[], "assignees":[]
        }])
        .to_string();
        let accept_lookup = || {
            let (stream, _) = listener.accept().unwrap();
            let request = read_synthetic_request(&stream, GITLAB_AUTH).unwrap();
            assert_eq!(request.method, "GET");
            assert_eq!(request.path, GITLAB_COLLECTION);
            assert!(request.query.split('&').any(|field| field == "page=1"));
            stream
        };
        for _ in 0..4 {
            respond(&mut accept_lookup(), &issues);
        }
        accept_lookup()
            .write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 12\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        for _ in 0..2 {
            respond(&mut accept_lookup(), &issues);
        }
    });
    let (_server, url) = start_server(&binary, store.root(), &home, root);
    wait_for_startup
        .recv_timeout(Duration::from_secs(30))
        .expect("observe the unapproved startup Trash sweep");
    let agent = test_agent(Duration::from_secs(30));
    let lookup = |operation| {
        agent
            .get(&format!(
                "{url}/checkouts/{checkout}/target-tickets?connection_id={CONNECTION}&operation_id={operation}"
            ))
            .header("x-hotsheet-secret", SECRET)
            .answer_status()
            .call()
    };
    let get = |operation| {
        let response = lookup(operation).unwrap();
        assert_eq!(response.status(), 200);
        json_body(response)
    };
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let native = get(OPERATION);
    assert_eq!(native["ticket"]["qualified_id"], format!("{CONNECTION}:42"));
    assert_eq!(native["ticket"]["transfer_operation_id"], OPERATION);
    assert_eq!(native["ticket"]["transferred_from"], ORIGINAL_TICKET);
    assert_eq!(native["created"], false);
    assert!(get("missing-synthetic-operation").is_null());
    assert!(
        !data.exists(),
        "unapproved recovery reads the native source"
    );

    let package = resources.join("gitlab");
    let trust = TrustStore::new(&home);
    trust.approve("gitlab", &package).unwrap();
    config.set_disabled(CONNECTION, true).unwrap();
    assert_eq!(
        refused(lookup(OPERATION), 409, "disabled recovery source")["code"],
        "target_source_disabled"
    );
    assert!(
        !data.exists(),
        "a disabled source cannot launch the package"
    );
    config.set_disabled(CONNECTION, false).unwrap();
    assert_eq!(get(OPERATION), native);
    assert!(data.is_dir(), "approved recovery launches its package");
    assert!(get("missing-synthetic-operation").is_null());
    assert_eq!(
        refused(lookup(OPERATION), 429, "approved lookup rate limit")["code"],
        "target_rate_limited"
    );

    assert!(trust.revoke("gitlab").unwrap());
    assert_eq!(get(OPERATION), native);
    fs::rename(&package, root.join("current-gitlab")).unwrap();
    install_unary_probe(&package, "gitlab");
    trust.approve("gitlab", &package).unwrap();
    assert_eq!(get(OPERATION), native);
    upstream
        .join()
        .expect("each recovery used one upstream lookup");
}
