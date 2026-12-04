//! HS2-9MMH5N: detail reads retain native aliases across package generations.

use std::fs;
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, StoreMetadata};
use serde_json::{Value, json};

use crate::AnswerStatus as _;

use super::{
    GITLAB_AUTH, SECRET, TITLE, collection::install_unary_probe, read_synthetic_request,
    register_gitlab_checkout, respond_with_status, serve_read, serve_startup_gitlab_trash_scan,
    stage_server, start_server,
};

const CONNECTION: &str = "legacy-gitlab";
const ISSUE: &str = "/projects/synthetic%2Fproject/issues";

#[test]
fn hs2_9mmh5n_detail_aliases_keep_canonical_ids_and_typed_errors() {
    let fixture = tempfile::tempdir().expect("isolated detail-alias fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    config
        .save(&[serde_json::from_value(json!({
            "id": CONNECTION, "provider": "gitlab", "locator": "synthetic/project",
            "settings": {
                "api_base": format!("http://{}", listener.local_addr().unwrap()),
                "credential": {"secret": "synthetic-server-key"},
            },
        }))
        .unwrap()])
        .unwrap();
    let checkout = register_gitlab_checkout(&home, root, &config, CONNECTION);
    let (scan_ready, startup_scan) = mpsc::channel();
    let backend = std::thread::spawn(move || serve_details(&listener, scan_ready));
    let (_running, url) = start_server(&server, store.root(), &home, root);
    startup_scan.recv_timeout(Duration::from_secs(60)).unwrap();
    let agent = crate::test_agent(Duration::from_secs(25));
    let exercise = || exercise_routes(&agent, &url, &checkout);

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    let trust = TrustStore::new(&home);
    exercise();
    assert!(!data.exists(), "unapproved package stays native");

    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "gitlab");
    trust.approve("gitlab", &installed).unwrap();
    exercise();
    assert!(
        data.is_dir(),
        "legacy package was contacted for negotiation"
    );

    fs::remove_dir_all(&data).unwrap();
    fs::rename(&installed, root.join("legacy-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("gitlab", &installed).unwrap();
    exercise();
    assert!(data.is_dir(), "current package handled the detail routes");
    backend.join().unwrap();
}

fn exercise_routes(agent: &ureq::Agent, url: &str, checkout: &str) {
    let provider_route = format!("/providers/{CONNECTION}/tickets");
    let checkout_route = format!("/checkouts/{checkout}/tickets");
    let read = |path: &str| {
        let response = match agent
            .get(&format!("{url}{path}"))
            .header("x-hotsheet-secret", SECRET)
            .answer_status()
            .call()
        {
            Ok(response) => response,
            Err(error) => panic!("detail transport failed on {path}: {error}"),
        };
        let status = response.status().as_u16();
        let body: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
        (status, body)
    };

    for path in [
        format!("{provider_route}/0042"),
        format!("{checkout_route}/{CONNECTION}:0042"),
        format!("{checkout_route}/0042"),
    ] {
        let (status, ticket) = read(&path);
        assert_eq!(status, 200, "{path}: {ticket}");
        assert_eq!(ticket["qualified_id"], format!("{CONNECTION}:42"));
        assert_eq!(ticket["title"], TITLE);
    }
    for (path, expected_status, diagnostic) in [
        (
            format!("{provider_route}/invalid"),
            409,
            "invalid native id",
        ),
        (
            format!("{checkout_route}/{CONNECTION}:invalid"),
            404,
            "no ticket matching",
        ),
        (format!("{provider_route}/9999"), 409, "not found"),
        (
            format!("{checkout_route}/{CONNECTION}:0087"),
            409,
            "unrelated native id",
        ),
    ] {
        let (status, body) = read(&path);
        assert_eq!(status, expected_status, "{path}: {body}");
        assert!(
            body["error"].as_str().unwrap().contains(diagnostic),
            "{body}"
        );
    }
}

fn serve_details(listener: &TcpListener, scan_ready: mpsc::Sender<()>) {
    serve_startup_gitlab_trash_scan(listener, scan_ready);
    let canonical = json!({
        "iid": 42, "title": TITLE, "state": "opened",
        "web_url": "https://gitlab.example.invalid/synthetic/project/-/issues/42",
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:01:00Z",
        "labels": [], "assignees": [],
    })
    .to_string();
    let detail = |id: &str| {
        let path = format!("{ISSUE}/{id}");
        serve_read(listener, &path, &canonical, GITLAB_AUTH);
        serve_read(listener, &format!("{path}/notes"), "[]", GITLAB_AUTH);
    };
    for _ in 0..3 {
        for _ in 0..3 {
            detail("0042");
        }
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, GITLAB_AUTH).unwrap();
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, format!("{ISSUE}/9999"));
        respond_with_status(&mut stream, "404 Not Found", r#"{"message":"missing"}"#);
        detail("0087");
    }
}
