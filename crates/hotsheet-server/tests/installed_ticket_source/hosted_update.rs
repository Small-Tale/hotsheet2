//! HS2-5P32MR: hosted updates resolve aliases and preserve the expected token.

use std::{
    fs,
    io::Write,
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    AnswerStatus, GITLAB_AUTH, SECRET, collection::install_unary_probe, json_body,
    read_synthetic_request, refused, register_gitlab_checkout, respond,
    serve_startup_gitlab_trash_scan, stage_server, start_server, test_agent,
};

const CONNECTION: &str = "hosted-update-gitlab";
const CANONICAL: &str = "/projects/synthetic%2Fproject/issues/42";
const ALIAS: &str = "/projects/synthetic%2Fproject/issues/00042";
const UNRELATED: &str = "/projects/synthetic%2Fproject/issues/00077";
const ORIGINAL: &str = "Synthetic original title";
const UPDATED: &str = "Synthetic new title";
const LIMITED: &str = "Synthetic rate-limited title";
const ORIGINAL_TOKEN: &str = "2026-01-01T00:01:00Z";
const UPDATED_TOKEN: &str = "2026-01-01T00:02:00Z";

#[test]
fn hs2_5p32mr_approved_hosted_update_resolves_the_alias_before_writing() {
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
    let attempts = Arc::new(AtomicUsize::new(0));
    let upstream_attempts = Arc::clone(&attempts);
    let (startup_seen, wait_for_startup) = mpsc::channel();
    let upstream = std::thread::spawn(move || {
        serve_startup_gitlab_trash_scan(&listener, startup_seen);
        serve_updates(&listener, &upstream_attempts);
    });
    let (_server, url) = start_server(&binary, store.root(), &home, root);
    wait_for_startup
        .recv_timeout(Duration::from_secs(30))
        .expect("observe the unapproved startup Trash sweep");
    let agent = test_agent(Duration::from_secs(30));
    let patch = |id, title, token| {
        let body = json!({
            "connection_id": CONNECTION, "native_id":id, "title":title, "expected_token":token
        });
        agent
            .patch(&format!("{url}/checkouts/{checkout}/target-tickets"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .answer_status()
            .send(&body.to_string())
    };
    let stale = || {
        let error = refused(patch("00042", UPDATED, "stale"), 409, "stale alias");
        assert_eq!(error["code"], "target_conflict");
    };
    let package = resources.join("gitlab");
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    stale();
    assert!(!data.exists(), "unapproved update stays native");
    let trust = TrustStore::new(&home);
    trust.approve("gitlab", &package).unwrap();
    config.set_disabled(CONNECTION, true).unwrap();
    let disabled = refused(
        patch("00042", UPDATED, ORIGINAL_TOKEN),
        409,
        "disabled update source",
    );
    assert_eq!(disabled["code"], "target_source_disabled");
    assert!(!data.exists(), "disabled update cannot launch its package");
    config.set_disabled(CONNECTION, false).unwrap();
    stale();
    assert!(data.is_dir(), "approved update launches its package");
    let unrelated = refused(
        patch("00077", UPDATED, ORIGINAL_TOKEN),
        409,
        "unrelated numeric resolution",
    );
    assert_eq!(unrelated["code"], "target_conflict");
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        0,
        "refusals precede writes"
    );

    let response = patch("00042", UPDATED, ORIGINAL_TOKEN).unwrap();
    assert_eq!(response.status(), 200);
    let saved = json_body(response);
    assert_eq!(saved["ticket"]["qualified_id"], format!("{CONNECTION}:42"));
    assert_eq!(saved["ticket"]["title"], UPDATED);
    assert_eq!(saved["ticket"]["concurrency_token"], UPDATED_TOKEN);
    assert_eq!(saved["created"], false);
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    let limited = refused(
        patch("00042", LIMITED, UPDATED_TOKEN),
        429,
        "a dispatched write rate limit",
    );
    assert_eq!(limited["code"], "target_rate_limited");
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        2,
        "no second write attempt"
    );

    fs::rename(&package, root.join("current-gitlab")).unwrap();
    install_unary_probe(&package, "gitlab");
    trust.approve("gitlab", &package).unwrap();
    stale();
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    upstream
        .join()
        .expect("observe canonical writes and older fallback");
}

fn serve_updates(listener: &TcpListener, attempts: &AtomicUsize) {
    let mut saved = issue(ORIGINAL, ORIGINAL_TOKEN);
    loop {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, GITLAB_AUTH).unwrap();
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", CANONICAL | ALIAS | UNRELATED) => {
                respond(&mut stream, &saved);
                if request.path == ALIAS && attempts.load(Ordering::SeqCst) == 2 {
                    return;
                }
            }
            ("GET", path) if path.ends_with("/notes") => respond(&mut stream, "[]"),
            ("PUT", CANONICAL) => {
                let patch: Value = serde_json::from_slice(&request.body).unwrap();
                match attempts.fetch_add(1, Ordering::SeqCst) {
                    0 => {
                        assert_eq!(patch["title"], UPDATED);
                        saved = issue(UPDATED, UPDATED_TOKEN);
                        respond(&mut stream, &saved);
                    }
                    1 => {
                        assert_eq!(patch["title"], LIMITED);
                        stream
                            .write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 10\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .unwrap();
                    }
                    _ => panic!("hosted update replayed a dispatched request"),
                }
            }
            _ => panic!(
                "unexpected provider request: {} {}",
                request.method, request.path
            ),
        }
    }
}

fn issue(title: &str, updated_at: &str) -> String {
    json!({
        "iid":42, "title":title, "description":"Synthetic details", "state":"opened",
        "created_at":"2026-01-01T00:00:00Z", "updated_at":updated_at,
        "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
        "labels":[], "assignees":[]
    })
    .to_string()
}
