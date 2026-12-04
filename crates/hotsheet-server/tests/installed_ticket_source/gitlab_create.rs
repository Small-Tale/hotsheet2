//! HS2-5P32MR: the approved GitLab package handles creation exactly once.

use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    SECRET, TOKEN, collection::install_unary_probe, read_synthetic_request, respond_with_status,
    stage_server, start_server,
};

const CONNECTION: &str = "legacy-gitlab";
const TITLE: &str = "Synthetic created ticket";
const DETAILS: &str = "Synthetic issue body";
const REJECTED: &str = "Synthetic rejected creation";

#[test]
fn hs2_5p32mr_installed_gitlab_creates_once_and_keeps_native_fallback() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let (server, resources) = stage_server(root);
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").expect("loopback GitLab fixture");
    let address = listener.local_addr().unwrap();
    let row: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION, "provider":"gitlab", "locator":"synthetic/project",
        "settings":{"api_base":format!("http://{address}"),
            "credential":{"secret":"synthetic-server-key"}}
    }))
    .expect("saved synthetic connection");
    config.save(&[row]).expect("seed provider registry");
    let attempts = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&attempts);
    let fixture_http = std::thread::spawn(move || serve_creates(listener, &seen));

    let (_server, url) = start_server(&server, store.root(), &home, root);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let request = || {
        agent
            .post(&format!("{url}/providers/{CONNECTION}/tickets"))
            .set("x-hotsheet-secret", SECRET)
            .set("content-type", "application/json")
    };
    let body = |title| {
        json!({
            "title":title,"details":DETAILS,"category":"task","priority":"high","tags":["fixture"]
        })
        .to_string()
    };
    let create = |expected_attempts| {
        let response = request()
            .send_string(&body(TITLE))
            .expect("authorized create");
        assert_eq!(response.status(), 201);
        let ticket: Value = serde_json::from_reader(response.into_reader()).expect("ticket JSON");
        assert_eq!(attempts.load(Ordering::SeqCst), expected_attempts);
        assert_eq!(
            ticket["qualified_id"],
            format!("{CONNECTION}:42"),
            "{ticket}"
        );
        assert_eq!(ticket["title"], TITLE);
        assert_eq!(ticket["category"], "task");
        assert_eq!(ticket["priority"], "high");
        assert_eq!(ticket["tags"], json!(["fixture"]));
        ticket
    };

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let native = create(1);
    assert!(
        !data.exists(),
        "unapproved creation uses the native provider"
    );

    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    fs::rename(&installed, &current).expect("save current fixture package");
    install_unary_probe(&installed, "gitlab");
    let trust = TrustStore::new(&home);
    trust
        .approve("gitlab", &installed)
        .expect("approve legacy package");
    assert_eq!(create(2), native, "legacy package keeps native creation");
    assert!(data.is_dir(), "legacy package reached the capability check");
    fs::remove_dir(&data).expect("reset synthetic process marker");
    fs::rename(&installed, root.join("legacy-gitlab")).expect("retire legacy package");
    fs::rename(&current, &installed).expect("restore current package");
    trust
        .approve("gitlab", &installed)
        .expect("approve current package");
    config
        .set_disabled(CONNECTION, true)
        .expect("disable saved source");
    let Err(ureq::Error::Status(409, refused)) = request().send_string(&body(TITLE)) else {
        panic!("disabled source should refuse create");
    };
    let refused: Value = serde_json::from_reader(refused.into_reader()).unwrap();
    assert!(refused["error"].as_str().unwrap().contains("disabled"));
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert!(
        !data.exists(),
        "disabled source cannot start even an approved child"
    );
    config
        .set_disabled(CONNECTION, false)
        .expect("re-enable saved source");

    assert_eq!(
        create(3),
        native,
        "approved package preserves native creation"
    );
    assert!(data.is_dir(), "the current package handled creation");
    let Err(ureq::Error::Status(429, response)) = request().send_string(&body(REJECTED)) else {
        panic!("upstream rejection should propagate");
    };
    assert_eq!(response.header("Retry-After"), Some("12"));
    let error: Value = serde_json::from_reader(response.into_reader()).unwrap();
    assert_eq!(error["code"], "provider_rate_limited");
    let message = error["error"].as_str().expect("provider error text");
    assert!(message.contains("rate limited"), "{error}");
    assert!(message.contains("12s"), "{error}");
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        4,
        "a failed runtime write cannot fall back"
    );
    drop(TcpStream::connect(address).expect("stop the completed loopback fixture"));
    fixture_http
        .join()
        .expect("all upstream mutations stayed within the fixture contract");
}

fn serve_creates(listener: TcpListener, attempts: &AtomicUsize) {
    loop {
        let (mut stream, _) = listener
            .accept()
            .expect("receive synthetic provider request");
        let Some(request) = read_synthetic_request(&stream, ("private-token", TOKEN)) else {
            break;
        };
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/projects/synthetic%2Fproject/issues");
        let body: Value = serde_json::from_slice(&request.body).expect("synthetic GitLab request");
        assert_eq!(body["description"], DETAILS);
        let labels = body["labels"]
            .as_str()
            .unwrap()
            .split(',')
            .collect::<Vec<_>>();
        assert_eq!(labels.len(), 3);
        assert!(labels.contains(&"category:task"));
        assert!(labels.contains(&"priority:high"));
        assert!(labels.contains(&"fixture"));
        attempts.fetch_add(1, Ordering::SeqCst);
        if body["title"] == REJECTED {
            stream.write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 12\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ).expect("report fixture rejection");
            continue;
        }
        assert_eq!(body["title"], TITLE);
        respond_with_status(
            &mut stream,
            "201 Created",
            &json!({
                "iid":42,"title":TITLE,"description":DETAILS,"state":"opened",
                "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
                "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
                "labels":labels,"assignees":[]
            })
            .to_string(),
        );
    }
}
