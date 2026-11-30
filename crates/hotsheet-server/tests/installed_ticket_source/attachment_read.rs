//! HS2-5P32MR: installed download preserves qualification, range and rendition selection.

use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::json;

use super::{
    JIRA_EMAIL, SECRET, TITLE, TOKEN, collection::install_unary_probe, serve_read, serve_request,
    stage_server, start_server,
};

const CONNECTION: &str = "legacy-jira";
const ISSUE: &str = "/rest/api/3/issue/SYNTH-42";
const RENDITION: &str = "synthetic";
const FIRST_CHUNK: usize = 1024 * 1024;
const TAIL: &str = "second chunk";

#[test]
fn hs2_5p32mr_installed_attachment_reads_preserve_visibility_and_range() {
    let fixture = tempfile::tempdir().expect("isolated attachment fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION,"provider":"jira","locator":"SYNTH",
        "settings":{
            "base_url":format!("http://{}",listener.local_addr().unwrap()),"email":JIRA_EMAIL,
            "credential":{"secret":"synthetic-server-key"}
        }
    }))
    .unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    config.save(&[connection]).unwrap();
    let project = root.join("checkout");
    fs::create_dir(&project).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register_registered_sources(
            &config,
            &project,
            Some("attachment-fixture"),
            None,
            vec![TicketSource {
                connection_id: CONNECTION.into(),
                provider: "jira".into(),
                locator: "SYNTH".into(),
            }],
            Some(CONNECTION.into()),
        )
        .unwrap();
    let (ready, startup_scan) = mpsc::channel();
    let fixture_http = std::thread::spawn(move || {
        let credential = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
        let auth = ("authorization", credential.as_str());
        serve_request(
            &listener,
            "POST",
            "/rest/api/3/search/jql",
            r#"{"issues":[],"isLast":true}"#,
            auth,
        );
        ready.send(()).unwrap();
        for _ in 0..3 {
            serve_attachment_reads(&listener, auth);
        }
    });
    let (_running, url) = start_server(&server, store.root(), &home, root);
    startup_scan
        .recv_timeout(Duration::from_secs(60))
        .expect("finish startup provider Trash scan");
    let routes = format!(
        "{url}/checkouts/{}/tickets/{CONNECTION}:SYNTH-42/attachments",
        checkout.id
    );
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("jira");
    assert_downloads(&agent, &routes);
    assert!(!data.exists(), "unapproved package stays native");

    let installed = resources.join("jira");
    let current = root.join("current-jira");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "jira");
    let trust = TrustStore::new(&home);
    trust.approve("jira", &installed).unwrap();
    assert_downloads(&agent, &routes);
    assert!(data.is_dir(), "legacy package reached capability check");
    fs::remove_dir(&data).unwrap();
    fs::rename(&installed, root.join("legacy-jira")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("jira", &installed).unwrap();
    assert_downloads(&agent, &routes);
    assert!(data.is_dir(), "approved current package handled download");
    fixture_http
        .join()
        .expect("only intended synthetic provider requests");
}

fn assert_downloads(agent: &ureq::Agent, routes: &str) {
    let get = |path: &str| {
        agent
            .get(&format!("{routes}/{path}"))
            .set("x-hotsheet-secret", SECRET)
    };
    let read_bytes = |response: ureq::Response| {
        let mut bytes = Vec::new();
        response.into_reader().read_to_end(&mut bytes).unwrap();
        bytes
    };
    let rendered = get("51").call().unwrap();
    assert_eq!(rendered.status(), 200);
    assert_eq!(rendered.header("Content-Type"), Some("image/png"));
    assert_eq!(read_bytes(rendered), RENDITION.as_bytes());
    let ranged = get("by-name/proof.png")
        .set("Range", "bytes=1-3")
        .call()
        .unwrap();
    assert_eq!(ranged.status(), 206);
    assert_eq!(ranged.header("Content-Range"), Some("bytes 1-3/9"));
    assert_eq!(read_bytes(ranged), b"ynt");
    let original = read_bytes(get("51/original").call().unwrap());
    assert_eq!(original.len(), FIRST_CHUNK + TAIL.len());
    assert!(original[..FIRST_CHUNK].iter().all(|byte| *byte == b'x'));
    assert_eq!(&original[FIRST_CHUNK..], TAIL.as_bytes());
    for path in ["52", "999"] {
        assert!(matches!(get(path).call(), Err(ureq::Error::Status(404, _))));
    }
}

fn serve_attachment_reads(listener: &TcpListener, auth: (&str, &str)) {
    let attachments = json!([
        {"id":"51","filename":"proof.png","created":"2026-01-01T00:00:00Z"},
        {"id":"52","filename":"hotsheet-51-crop-synthetic.png","created":"2026-01-01T00:00:01Z"}
    ]);
    let issue = json!({"key":"SYNTH-42","fields":{
        "summary":TITLE,"status":{"statusCategory":{"key":"new"}},"issuetype":{"name":"Task"},
        "labels":[],"created":"2026-01-01T00:00:00Z","updated":"2026-01-01T00:01:00Z",
        "attachment":attachments
    }})
    .to_string();
    let metadata = json!({
        "fields":{"attachment":attachments},
        "properties":{"hotsheet.attachment.51":{"rendition_id":"52"}}
    })
    .to_string();
    let original = "x".repeat(FIRST_CHUNK) + TAIL;
    for content_id in [Some("52"), Some("52"), Some("51"), None, None] {
        serve_read(listener, ISSUE, &issue, auth);
        serve_read(
            listener,
            &format!("{ISSUE}/comment"),
            r#"{"total":0,"comments":[]}"#,
            auth,
        );
        serve_read(listener, ISSUE, &metadata, auth);
        if let Some(id) = content_id {
            serve_read(listener, ISSUE, &metadata, auth);
            let bytes = if id == "51" {
                original.as_str()
            } else {
                RENDITION
            };
            serve_read(
                listener,
                &format!("/rest/api/3/attachment/content/{id}"),
                bytes,
                auth,
            );
        }
    }
}
