//! HS2-5P32MR: hosted creates recover a committed write whose answer was lost.

use std::{fs, net::TcpListener, sync::mpsc, time::Duration};

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    AnswerStatus, GITLAB_AUTH, GITLAB_COLLECTION, SECRET, collection::install_unary_probe,
    json_body, read_synthetic_request, refused, register_gitlab_checkout, respond,
    serve_startup_gitlab_trash_scan, stage_server, start_server, test_agent,
};

const CONNECTION: &str = "hosted-create-gitlab";
const OPERATION: &str = "synthetic-unanswered-create";
const PLANNER: &str = "synthetic-planner";
const TITLE: &str = "Synthetic hosted target";

#[test]
fn hs2_5p32mr_approved_hosted_create_recovers_its_lost_answer_without_a_second_post() {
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
        let accept = |method| {
            let (stream, _) = listener.accept().unwrap();
            let request = read_synthetic_request(&stream, GITLAB_AUTH).unwrap();
            assert_eq!(request.method, method);
            assert_eq!(request.path, GITLAB_COLLECTION);
            (stream, request)
        };
        // The host's existence check and the provider's provenance check both miss.
        for _ in 0..2 {
            respond(&mut accept("GET").0, "[]");
        }
        let (response, request) = accept("POST");
        let submitted: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(submitted["title"], TITLE);
        let description = submitted["description"].as_str().unwrap();
        let marker = description
            .strip_prefix("Synthetic details\n\n<!-- hotsheet-transfer ")
            .and_then(|marker| marker.strip_suffix(" -->"))
            .expect("create carries the transfer marker");
        assert_eq!(
            serde_json::from_str::<Value>(marker).unwrap(),
            json!({"operation":OPERATION, "source":format!("{PLANNER}:12")})
        );
        let issues = json!([{
            "iid":42, "title":TITLE, "state":"opened", "description":description,
            "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:01:00Z",
            "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
            "labels":[], "assignees":[]
        }])
        .to_string();
        drop(response);
        // Recovery, then the original retry, conflicting retry and older package.
        for _ in 0..7 {
            respond(&mut accept("GET").0, &issues);
        }
    });
    let (_server, url) = start_server(&binary, store.root(), &home, root);
    wait_for_startup
        .recv_timeout(Duration::from_secs(30))
        .expect("observe the unapproved startup Trash sweep");
    let agent = test_agent(Duration::from_secs(30));
    let target = format!("{url}/checkouts/{checkout}/target-tickets");
    let create = |origin| {
        let body = json!({
            "connection_id": CONNECTION, "operation_id": OPERATION,
            "source":{"connection_id":PLANNER,"native_id":origin},
            "title": TITLE, "details": "Synthetic details"
        });
        agent
            .post(&target)
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .answer_status()
            .send(&body.to_string())
    };
    let package = resources.join("gitlab");
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let trust = TrustStore::new(&home);
    trust.approve("gitlab", &package).unwrap();
    config.set_disabled(CONNECTION, true).unwrap();
    assert_eq!(
        refused(create("12"), 409, "disabled create source")["code"],
        "target_source_disabled"
    );
    assert!(!data.exists(), "disabled create cannot start a package");
    config.set_disabled(CONNECTION, false).unwrap();
    let lost = create("12").unwrap();
    assert!(
        lost.status().is_server_error(),
        "lost create reply is a failure"
    );
    assert_eq!(json_body(lost)["code"], "target_operation_failed");
    assert!(data.is_dir(), "approved create launches its package");

    let recovery = agent
        .get(&format!(
            "{target}?connection_id={CONNECTION}&operation_id={OPERATION}"
        ))
        .header("x-hotsheet-secret", SECRET)
        .call()
        .unwrap();
    let recovered = json_body(recovery);
    assert_eq!(
        recovered["ticket"]["qualified_id"],
        format!("{CONNECTION}:42")
    );
    assert_eq!(recovered["ticket"]["transfer_operation_id"], OPERATION);
    assert_eq!(
        recovered["ticket"]["transferred_from"],
        format!("{PLANNER}:12")
    );
    assert_eq!(recovered["created"], false);
    let replay = |origin| {
        let response = create(origin).unwrap();
        assert_eq!(response.status(), 200);
        json_body(response)
    };
    assert_eq!(replay("12"), recovered);
    assert_eq!(
        refused(create("99"), 409, "operation owned by another source")["code"],
        "target_conflict"
    );

    fs::rename(&package, root.join("current-gitlab")).unwrap();
    install_unary_probe(&package, "gitlab");
    trust.approve("gitlab", &package).unwrap();
    assert_eq!(replay("12"), recovered);
    upstream
        .join()
        .expect("recover and replay after exactly one POST");
}
