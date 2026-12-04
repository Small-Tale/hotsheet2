//! HS2-5P32MR: ordinary field updates keep source identity, stale errors and provider timing.

use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    SECRET, TOKEN, collection::install_unary_probe, read_synthetic_request, respond, serve_read,
    stage_server, start_server,
};

const CONNECTION: &str = "legacy-gitlab";
const ISSUE: &str = "/projects/synthetic%2Fproject/issues/42";
const INITIAL: &str = "2026-01-01T00:01:00Z";
const UPDATED: &str = "2026-01-01T00:02:00Z";
const TITLE: &str = "Synthetic updated title";
const REJECTED: &str = "Synthetic rate-limited update";

#[test]
fn hs2_5p32mr_installed_field_updates_preserve_timing_and_stale_errors() {
    let fixture = tempfile::tempdir().expect("isolated update fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION,"provider":"gitlab","locator":"synthetic/project",
        "settings":{"api_base":base,"credential":{"secret":"synthetic-server-key"}}
    }))
    .unwrap();
    config.save(&[connection]).unwrap();
    let sent = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&sent);
    let fixture_http = std::thread::spawn(move || serve_updates(&listener, &seen));
    let (_running, url) = start_server(&server, store.root(), &home, root);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let request = || {
        agent
            .patch(&format!("{url}/providers/{CONNECTION}/tickets/42"))
            .set("x-hotsheet-secret", SECRET)
            .set("content-type", "application/json")
    };
    let patch =
        |title: &str, token: &str| json!({"title":title,"expected_token":token}).to_string();
    let stale = |count| {
        let Err(ureq::Error::Status(409, response)) = request().send_string(&patch(TITLE, "stale"))
        else {
            panic!("a stale update must return its typed conflict");
        };
        let error: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert_eq!(error["code"], "ticket_changed", "{error}");
        assert!(
            error["error"]
                .as_str()
                .unwrap()
                .contains(&format!("{CONNECTION}:42"))
        );
        assert_eq!(
            sent.load(Ordering::SeqCst),
            count,
            "stale fields never write"
        );
        error
    };
    let update = |count| {
        let response = request()
            .send_string(&patch(TITLE, INITIAL))
            .expect("edit fields");
        assert_timing(
            response
                .header("server-timing")
                .expect("provider timing header"),
        );
        let result: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert_eq!(result["qualified_id"], format!("{CONNECTION}:42"));
        assert_eq!(result["title"], TITLE);
        assert_eq!(result["concurrency_token"], UPDATED);
        assert_eq!(sent.load(Ordering::SeqCst), count);
        result
    };

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let native_stale = stale(0);
    let native = update(1);
    assert!(!data.exists(), "unapproved package remains native");
    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    fs::rename(&installed, &current).unwrap();
    // The diagnostic package advertises Update but has no timing method.
    install_unary_probe(&installed, "gitlab");
    let trust = TrustStore::new(&home);
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(stale(1), native_stale);
    assert_eq!(update(2), native, "untimed packages preserve native timing");
    assert!(data.is_dir(), "legacy package reached its capability check");
    fs::remove_dir(&data).unwrap();
    fs::rename(&installed, root.join("legacy-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(
        stale(2),
        native_stale,
        "the typed stale response stays qualified"
    );
    assert_eq!(
        update(3),
        native,
        "the timed package preserves the native result"
    );
    assert!(data.is_dir(), "current package handled field updates");
    let Err(ureq::Error::Status(429, response)) = request().send_string(&patch(REJECTED, INITIAL))
    else {
        panic!("a dispatched provider error must return directly");
    };
    assert_eq!(response.header("Retry-After"), Some("19"));
    let error: Value = serde_json::from_reader(response.into_reader()).unwrap();
    assert_eq!(error["code"], "provider_rate_limited");
    assert!(error["error"].as_str().unwrap().contains("19s"), "{error}");
    assert_eq!(
        sent.load(Ordering::SeqCst),
        4,
        "a runtime error never replays the write"
    );
    fixture_http
        .join()
        .expect("expected synthetic update exchanges");
}

fn assert_timing(header: &str) {
    let timings = header
        .split(", ")
        .map(|phase| {
            let (name, millis) = phase.split_once(";dur=").expect("named duration");
            (
                name,
                millis.parse::<f64>().expect("duration in milliseconds"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        timings.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        [
            "provider_read",
            "provider_token",
            "provider_write",
            "provider_ack",
            "provider_queue",
            "provider_total",
        ],
    );
    assert!(
        timings
            .iter()
            .all(|(_, millis)| millis.is_finite() && *millis >= 0.0)
    );
    assert!(timings[0].1 + timings[2].1 > 0.0, "{header}");
    assert_eq!(timings[4].1, 0.0, "synchronous edits have no queue wait");
}

fn issue(title: &str, updated: &str) -> String {
    json!({
        "iid":42,"title":title,"description":"Synthetic details","state":"opened",
        "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
        "created_at":"2026-01-01T00:00:00Z","updated_at":updated,
        "labels":["category:task","priority:high","fixture"],"assignees":[]
    })
    .to_string()
}

fn serve_updates(listener: &TcpListener, attempts: &AtomicUsize) {
    let auth = ("private-token", TOKEN);
    let existing = issue("Synthetic existing issue", INITIAL);
    for (stale, reject) in [
        (true, false),
        (false, false),
        (true, false),
        (false, false),
        (true, false),
        (false, false),
        (false, true),
    ] {
        serve_read(listener, ISSUE, &existing, auth);
        if stale {
            continue;
        }
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, auth).unwrap();
        assert_eq!(request.method, "PUT");
        assert_eq!(request.path, ISSUE);
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["title"], if reject { REJECTED } else { TITLE });
        assert_eq!(body["description"], "Synthetic details");
        assert_eq!(body["state_event"], "reopen");
        attempts.fetch_add(1, Ordering::SeqCst);
        if reject {
            stream.write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 19\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ).unwrap();
        } else {
            respond(&mut stream, &issue(TITLE, UPDATED));
        }
    }
}
