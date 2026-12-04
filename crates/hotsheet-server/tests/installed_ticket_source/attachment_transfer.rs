//! HS2-5P32MR: installed checkout attachment transfers preserve qualification and metadata.

use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use crate::AnswerStatus as _;

use super::{
    JIRA_EMAIL, SECRET, TITLE, TOKEN, collection::install_unary_probe,
    read_bounded_synthetic_request, read_synthetic_request, respond, respond_with_status,
    serve_read, serve_request, stage_server, start_server,
};

#[path = "attachment_copy.rs"]
mod copy;
#[path = "attachment_delete.rs"]
mod deletion;
#[path = "hosted_transfer.rs"]
mod hosted;
#[path = "attachment_markup.rs"]
mod markup;

const CONNECTION: &str = "synthetic-attachment-transfer";
const ISSUE: &str = "/rest/api/3/issue/SYNTH-42";
const RENDITION: &str = "synthetic";
const FIRST_CHUNK: usize = 1024 * 1024;
const TAIL: &str = "second chunk";

#[test]
fn hs2_5p32mr_installed_attachment_reads_preserve_visibility_and_range() {
    check_attachment_route(serve_attachment_reads, assert_downloads);
}

#[test]
fn hs2_5p32mr_installed_attachment_upload_stages_bytes_and_preserves_metadata() {
    check_attachment_route(serve_attachment_uploads, assert_uploads);
}

fn check_attachment_route(
    serve: fn(&TcpListener, (&str, &str)),
    assert_route: fn(&ureq::Agent, &str),
) {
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
            serve(&listener, auth);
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
    let agent = crate::test_agent(Duration::from_secs(30));
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("jira");
    assert_route(&agent, &routes);
    assert!(!data.exists(), "unapproved package stays native");

    let installed = resources.join("jira");
    let current = root.join("current-jira");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "jira");
    let trust = TrustStore::new(&home);
    trust.approve("jira", &installed).unwrap();
    assert_route(&agent, &routes);
    assert!(data.is_dir(), "legacy package reached capability check");
    fs::remove_dir_all(&data).unwrap();
    fs::rename(&installed, root.join("legacy-jira")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("jira", &installed).unwrap();
    assert_route(&agent, &routes);
    assert!(
        data.is_dir(),
        "approved current package handled attachment route"
    );
    fixture_http
        .join()
        .expect("only intended synthetic provider requests");
}

fn assert_downloads(agent: &ureq::Agent, routes: &str) {
    let get = |path: &str| {
        agent
            .get(&format!("{routes}/{path}"))
            .header("x-hotsheet-secret", SECRET)
    };
    let read_bytes = |response: crate::Reply| {
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .read_to_end(&mut bytes)
            .unwrap();
        bytes
    };
    let rendered = get("51").call().unwrap();
    assert_eq!(rendered.status(), 200);
    assert_eq!(
        hotsheet_http::header(&rendered, "Content-Type"),
        Some("image/png")
    );
    assert_eq!(read_bytes(rendered), RENDITION.as_bytes());
    let ranged = get("by-name/proof.png")
        .header("Range", "bytes=1-3")
        .call()
        .unwrap();
    assert_eq!(ranged.status(), 206);
    assert_eq!(
        hotsheet_http::header(&ranged, "Content-Range"),
        Some("bytes 1-3/9")
    );
    assert_eq!(read_bytes(ranged), b"ynt");
    let original = read_bytes(get("51/original").call().unwrap());
    assert_eq!(original.len(), FIRST_CHUNK + TAIL.len());
    assert!(original[..FIRST_CHUNK].iter().all(|byte| *byte == b'x'));
    assert_eq!(&original[FIRST_CHUNK..], TAIL.as_bytes());
    for path in ["52", "999"] {
        assert!(matches!(
            get(path).call(),
            Err(ureq::Error::StatusCode(404))
        ));
    }
}

fn serve_attachment_reads(listener: &TcpListener, auth: (&str, &str)) {
    let attachments = json!([
        {"id":"51","filename":"proof.png","created":"2026-01-01T00:00:00Z"},
        {"id":"52","filename":"hotsheet-51-crop-synthetic.png","created":"2026-01-01T00:00:01Z"}
    ]);
    let issue = attachment_issue(&attachments);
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

fn attachment_issue(attachments: &Value) -> String {
    attachment_issue_for("SYNTH-42", attachments)
}

fn attachment_issue_for(key: &str, attachments: &Value) -> String {
    json!({"key":key,"fields":{
        "summary":TITLE,"status":{"statusCategory":{"key":"new"}},"issuetype":{"name":"Task"},
        "labels":[],"created":"2026-01-01T00:00:00Z","updated":"2026-01-01T00:01:00Z",
        "attachment":attachments
    }})
    .to_string()
}

const UPLOAD_FILENAME: &str = "Synthetic capture.bin";

fn upload_metadata() -> Value {
    json!({
        "batch_id":"synthetic-batch",
        "batch_label":"Synthetic evidence",
        "actor":{"role":"ai","identity":"synthetic-agent"},
        "purpose":"correctness_evidence"
    })
}

fn assert_uploads(agent: &ureq::Agent, routes: &str) {
    let post = || agent.post(routes).header("x-hotsheet-secret", SECRET);
    assert!(matches!(
        post().send(&b"x"[..]),
        Err(ureq::Error::StatusCode(400))
    ));
    assert!(matches!(
        post()
            .header("x-hotsheet-filename", UPLOAD_FILENAME)
            .header("x-hotsheet-actor-identity", "synthetic-agent")
            .send(&b"x"[..]),
        Err(ureq::Error::StatusCode(400))
    ));

    let mut payload = vec![b'x'; FIRST_CHUNK];
    payload.extend_from_slice(TAIL.as_bytes());
    let reply = post()
        .header("x-hotsheet-filename", "Synthetic%20capture.bin")
        .header("x-hotsheet-filename-encoding", "percent")
        .header("x-hotsheet-attachment-batch", "synthetic-batch")
        .header("x-hotsheet-attachment-batch-label", "Synthetic evidence")
        .header("x-hotsheet-actor-role", "ai")
        .header("x-hotsheet-actor-identity", "synthetic-agent")
        .header("x-hotsheet-attachment-purpose", "correctness_evidence")
        .send(payload.as_slice())
        .unwrap();
    assert_eq!(reply.status(), 201);
    let body: Value = serde_json::from_reader(reply.into_body().into_reader()).unwrap();
    assert_eq!(body["native_id"], "SYNTH-42");
    assert_eq!(body["qualified_id"], format!("{CONNECTION}:SYNTH-42"));
    assert_eq!(body["store"], CONNECTION);
    let attachments = body["attachments"].as_array().unwrap();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0]["id"], "53");
    assert_eq!(attachments[0]["filename"], UPLOAD_FILENAME);
    for (field, value) in upload_metadata().as_object().unwrap() {
        assert_eq!(&attachments[0][field], value);
    }

    // One complete empty staging attempt can still be refused by the provider.
    // The fixture expects no native replay after that committed request.
    let (error, retry_after) = crate::rate_limited(
        post()
            .answer_status()
            .header("x-hotsheet-filename", UPLOAD_FILENAME)
            .send(&b""[..]),
        "the provider rate limit must stay a typed HTTP 429",
    );
    assert_eq!(retry_after.as_deref(), Some("1"));
    assert_eq!(error["code"], "provider_rate_limited");
}

fn serve_attachment_uploads(listener: &TcpListener, auth: (&str, &str)) {
    serve_read(
        listener,
        ISSUE,
        r#"{"fields":{"attachment":[]},"properties":{}}"#,
        auth,
    );
    let attachment = json!({"id":"53","filename":UPLOAD_FILENAME,"created":"2026-01-01T00:00:00Z"});
    let files = json!([attachment]);
    let mut payload = vec![b'x'; FIRST_CHUNK];
    payload.extend_from_slice(TAIL.as_bytes());
    let upload_id = receive_multipart(
        listener,
        auth,
        ISSUE,
        &payload,
        "200 OK",
        &files.to_string(),
    );
    assert!(upload_id.parse::<hotsheet_model::Ulid>().is_ok());

    let (mut stream, _) = listener.accept().unwrap();
    let property = read_synthetic_request(&stream, auth).unwrap();
    assert_eq!(property.method, "PUT");
    assert_eq!(
        property.path,
        format!("{ISSUE}/properties/hotsheet.attachment.53")
    );
    let mut record = upload_metadata();
    record["hotsheet_id"] = json!(upload_id);
    assert_eq!(
        serde_json::from_slice::<Value>(&property.body).unwrap(),
        record
    );
    respond(&mut stream, "{}");

    serve_read(listener, ISSUE, &attachment_issue(&files), auth);
    serve_read(
        listener,
        &format!("{ISSUE}/comment"),
        r#"{"total":0,"comments":[]}"#,
        auth,
    );
    let snapshot = json!({
        "fields":{"attachment":files},
        "properties":{"hotsheet.attachment.53":record}
    })
    .to_string();
    serve_read(listener, ISSUE, &snapshot, auth);

    serve_read(listener, ISSUE, &snapshot, auth);
    let refused = receive_multipart(listener, auth, ISSUE, &[], "429 Too Many Requests", "{}");
    assert!(refused.parse::<hotsheet_model::Ulid>().is_ok());
}

fn receive_multipart(
    listener: &TcpListener,
    auth: (&str, &str),
    issue: &str,
    expected: &[u8],
    status: &str,
    body: &str,
) -> String {
    let (mut stream, _) = listener.accept().unwrap();
    let request = read_bounded_synthetic_request(&stream, auth, expected.len() + 512).unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, format!("{issue}/attachments"));
    let fields_end = request
        .body
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let fields = std::str::from_utf8(&request.body[..fields_end]).unwrap();
    let mut fields = fields.split("\r\n");
    let boundary = fields.next().unwrap();
    let id = boundary.strip_prefix("------hotsheet-").unwrap();
    assert_eq!(
        fields.next().unwrap(),
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{UPLOAD_FILENAME}\"")
    );
    assert_eq!(
        fields.next().unwrap(),
        "Content-Type: application/octet-stream"
    );
    assert!(fields.next().is_none());
    let trailer = format!("\r\n{boundary}--\r\n");
    assert_eq!(
        request.body[fields_end + 4..]
            .strip_suffix(trailer.as_bytes())
            .unwrap(),
        expected
    );
    respond_with_status(&mut stream, status, body);
    id.to_owned()
}
