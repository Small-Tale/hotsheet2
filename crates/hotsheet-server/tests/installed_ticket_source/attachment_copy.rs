//! HS2-ZGKCGK: standalone attachment copies negotiate both qualified connections.

use std::collections::BTreeSet;
use std::fs;
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use crate::AnswerStatus as _;

use super::super::{
    JIRA_EMAIL, SECRET, TOKEN, collection::install_unary_probe, read_synthetic_request, respond,
    serve_read, stage_server, start_server,
};
use super::{FIRST_CHUNK, TAIL, UPLOAD_FILENAME, attachment_issue_for, receive_multipart};

const SOURCE: &str = "copy-source";
const DESTINATION: &str = "copy-destination";
const SOURCE_ALIAS: &str = "/source/rest/api/3/issue/synth-42";
const SOURCE_CANONICAL: &str = "/source/rest/api/3/issue/SYNTH-42";
const DESTINATION_ALIAS: &str = "/destination/rest/api/3/issue/dest-43";
const DESTINATION_CANONICAL: &str = "/destination/rest/api/3/issue/DEST-43";
const COMMENTS: &str = r#"{"total":0,"comments":[]}"#;

#[test]
fn hs2_zgkcgk_standalone_attachment_copy_preserves_aliases_in_each_package_mode() {
    let fixture = tempfile::tempdir().expect("isolated copy fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let connections = [
        (SOURCE, "SYNTH", "source"),
        (DESTINATION, "DEST", "destination"),
    ]
    .map(|(id, locator, path)| {
        serde_json::from_value::<ProviderConnection>(json!({
            "id":id, "provider":"jira", "locator":locator,
            "settings":{
                "base_url":format!("http://{}/{path}", listener.local_addr().unwrap()),
                "email":JIRA_EMAIL, "credential":{"secret":"synthetic-server-key"},
            }
        }))
        .unwrap()
    });
    config.save(&connections).unwrap();
    let checkout = root.join("checkout");
    fs::create_dir(&checkout).unwrap();
    CheckoutRegistry::new(home.join("checkouts.json"))
        .register_registered_sources(
            &config,
            &checkout,
            Some("attachment-copy-fixture"),
            None,
            connections
                .iter()
                .map(|connection| TicketSource {
                    connection_id: connection.id.clone(),
                    provider: connection.provider.clone(),
                    locator: connection.locator.clone(),
                })
                .collect(),
            Some(SOURCE.into()),
        )
        .unwrap();

    let (ready, startup_scan) = mpsc::channel();
    let backend = std::thread::spawn(move || serve_copy(&listener, ready));
    let (_running, url) = start_server(&server, store.root(), &home, root);
    startup_scan.recv_timeout(Duration::from_secs(60)).unwrap();
    let agent = crate::test_agent(Duration::from_secs(25));
    let exercise = |mode| assert_copy(&agent, &url, mode);

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("jira");
    let installed = resources.join("jira");
    let current = root.join("current-jira");
    let trust = TrustStore::new(&home);
    exercise("native");
    assert!(!data.exists(), "unapproved copy stays native");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "jira");
    trust.approve("jira", &installed).unwrap();
    exercise("legacy");
    assert!(
        data.is_dir(),
        "legacy package reached capability negotiation"
    );
    fs::remove_dir_all(&data).unwrap();
    fs::rename(&installed, root.join("legacy-jira")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("jira", &installed).unwrap();
    exercise("installed");
    assert!(
        data.is_dir(),
        "approved current package reached the copy route"
    );
    backend.join().unwrap();
}

fn assert_copy(agent: &ureq::Agent, url: &str, mode: &str) {
    let copy = |scenario: &str, attachment_id: &str, destination_id: &str| {
        let body = json!({
            "source":{"connection_id":SOURCE,"native_id":"synth-42","attachment_id":attachment_id},
            "destination":{"connection_id":DESTINATION,"native_id":destination_id}
        });
        let started = Instant::now();
        let response = match agent
            .post(&format!("{url}/provider-attachments/copy"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .answer_status()
            .send(&body.to_string())
        {
            Ok(response) => response,
            Err(error) => panic!(
                "{mode} {scenario} attachment copy transport failed after {:?}: {error}",
                started.elapsed()
            ),
        };
        let status = response.status().as_u16();
        let result: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
        (status, result)
    };
    let (status, missing) = copy("missing", "999", "dest-43");
    assert_eq!(status, 404, "{missing}");
    assert!(missing["error"].as_str().unwrap().contains("999"));
    let (status, refused) = copy("cropped", "52", "dest-43");
    assert_eq!(status, 409, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("cropped attachments")
    );
    let (status, invalid) = copy("invalid destination", "51", "bad destination");
    assert_eq!(status, 409, "{invalid}");
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("invalid native id")
    );
    let (status, copied) = copy("valid", "51", "dest-43");
    assert_eq!(status, 201, "{copied}");
    assert_eq!(copied["qualified_id"], format!("{DESTINATION}:DEST-43"));
    let file = &copied["attachments"][0];
    assert_eq!(file["filename"], UPLOAD_FILENAME);
    for key in ["batch_id", "batch_label", "actor", "purpose", "crop"] {
        assert!(file.get(key).is_none(), "{key} must stay unset: {file}");
    }
}

fn serve_copy(listener: &TcpListener, ready: mpsc::Sender<()>) {
    let credential = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
    let auth = ("authorization", credential.as_str());
    let mut remaining = BTreeSet::from([
        "/source/rest/api/3/search/jql",
        "/destination/rest/api/3/search/jql",
    ]);
    while !remaining.is_empty() {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, auth).unwrap();
        assert_eq!(request.method, "POST");
        assert!(remaining.remove(request.path.as_str()), "{}", request.path);
        respond(&mut stream, r#"{"issues":[],"isLast":true}"#);
    }
    ready.send(()).unwrap();

    let source_files = json!([
        {"id":"51","filename":UPLOAD_FILENAME,"created":"2026-01-01T00:00:00Z"},
        {"id":"52","filename":"cropped.png","created":"2026-01-01T00:00:01Z"},
    ]);
    let source_issue = attachment_issue_for("SYNTH-42", &source_files);
    let source_snapshot = json!({
        "fields":{"attachment":source_files},
        "properties":{
            "hotsheet.attachment.51":{
                "batch_id":"source-batch","batch_label":"Synthetic batch",
                "actor":{"role":"human"},"purpose":"problem_evidence"
            },
            "hotsheet.attachment.52":{"crop":{"x":1,"y":1,"width":16,"height":16}}
        }
    })
    .to_string();
    let destination_empty = attachment_issue_for("DEST-43", &json!([]));
    let payload = "x".repeat(FIRST_CHUNK) + TAIL;
    let source_detail = || {
        serve_read(listener, SOURCE_ALIAS, &source_issue, auth);
        serve_read(listener, &format!("{SOURCE_ALIAS}/comment"), COMMENTS, auth);
        serve_read(listener, SOURCE_ALIAS, &source_snapshot, auth);
    };
    let source_bytes = |source| {
        serve_read(listener, source, &source_snapshot, auth);
        serve_read(
            listener,
            "/source/rest/api/3/attachment/content/51",
            &payload,
            auth,
        );
    };
    for installed in [false, false, true] {
        source_detail(); // Missing and cropped files stop before any destination request.
        source_detail();
        source_detail(); // Installed validation rejects a bad destination before streaming.
        if !installed {
            source_bytes(SOURCE_ALIAS);
        }
        source_detail();
        let (source, destination) = if installed {
            serve_read(listener, DESTINATION_ALIAS, &destination_empty, auth);
            serve_read(
                listener,
                &format!("{DESTINATION_ALIAS}/comment"),
                COMMENTS,
                auth,
            );
            (SOURCE_CANONICAL, DESTINATION_CANONICAL)
        } else {
            (SOURCE_ALIAS, DESTINATION_ALIAS)
        };
        source_bytes(source);
        let upload_id =
            serve_destination(listener, auth, destination, "DEST-43", payload.as_bytes());
        assert!(upload_id.parse::<hotsheet_model::Ulid>().is_ok());
    }
}

pub(super) fn serve_destination(
    listener: &TcpListener,
    auth: (&str, &str),
    path: &str,
    native_id: &str,
    payload: &[u8],
) -> String {
    serve_read(
        listener,
        path,
        r#"{"fields":{"attachment":[]},"properties":{}}"#,
        auth,
    );
    let files = json!([{"id":"53","filename":UPLOAD_FILENAME,"created":"2026-01-01T00:00:00Z"}]);
    let upload_id = receive_multipart(listener, auth, path, payload, "200 OK", &files.to_string());
    let (mut stream, _) = listener.accept().unwrap();
    let request = read_synthetic_request(&stream, auth).unwrap();
    assert_eq!(request.method, "PUT");
    assert_eq!(
        request.path,
        format!("{path}/properties/hotsheet.attachment.53")
    );
    let record = json!({"hotsheet_id":upload_id});
    assert_eq!(
        serde_json::from_slice::<Value>(&request.body).unwrap(),
        record
    );
    respond(&mut stream, "{}");
    serve_read(
        listener,
        path,
        &attachment_issue_for(native_id, &files),
        auth,
    );
    serve_read(listener, &format!("{path}/comment"), COMMENTS, auth);
    let snapshot = json!({
        "fields":{"attachment":files},
        "properties":{"hotsheet.attachment.53":record}
    })
    .to_string();
    serve_read(listener, path, &snapshot, auth);
    upload_id
}
