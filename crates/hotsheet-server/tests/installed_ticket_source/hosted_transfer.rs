//! HS2-W5ZBNH: the hosted transfer preserves qualified provenance across package modes.

use std::fs;
use std::net::TcpListener;
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{
    FsStore, GitProvider, ProviderConfigRegistry, ProviderConnection, StoreMetadata,
    TicketProvider, git_connection_id,
};
use serde_json::{Value, json};

use crate::AnswerStatus as _;

use super::super::{
    JIRA_EMAIL, SECRET, TOKEN, collection::UnaryFallback, plugin_pid, read_synthetic_request,
    respond_with_status, serve_read, serve_request, stage_server, start_server,
};
use super::{UPLOAD_FILENAME, attachment_issue_for, copy::serve_destination};

const SOURCE: &str = "transfer-source";
const DESTINATION: &str = "transfer-destination";
const SOURCE_ISSUES: &str = "/source/rest/api/3/issue";
const DESTINATION_ISSUES: &str = "/destination/rest/api/3/issue";
const COMMENTS: &str = r#"{"total":0,"comments":[]}"#;
const COPY_ALIAS: &str = "synth-42";
const MOVE_ALIAS: &str = "synth-43";
const PAYLOAD: &str = "synthetic copied ticket attachment";
const MODES: [(&str, &str); 3] = [
    ("native", "DEST-41"),
    ("legacy", "DEST-42"),
    ("installed", "DEST-43"),
];

#[test]
fn hs2_w5zbnh_hosted_copy_and_move_select_approved_providers() {
    let fixture = tempfile::tempdir().expect("isolated transfer fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let local_id = git_connection_id(&store);
    let local = GitProvider::new(&local_id, store.clone());
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let connections = [
        (SOURCE, "SYNTH", "source"),
        (DESTINATION, "DEST", "destination"),
    ]
    .map(|(id, locator, path)| {
        serde_json::from_value::<ProviderConnection>(json!({
            "id":id,"provider":"jira","locator":locator,
            "settings":{
                "base_url":format!("http://{}/{path}", listener.local_addr().unwrap()),
                "email":JIRA_EMAIL,"credential":{"secret":"synthetic-server-key"}
            }
        }))
        .unwrap()
    });
    config.save(&connections).unwrap();
    let backend_local_id = local_id.clone();
    let backend = std::thread::spawn(move || serve_transfers(&listener, &backend_local_id));
    let (_running, url) = start_server(&server, store.root(), &home, root);
    let agent = crate::test_agent(Duration::from_secs(30));
    let jira_data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("jira");
    let installed = resources.join("jira");
    let trust = TrustStore::new(&home);
    let mut fallback = None;

    for (index, (mode, destination_id)) in MODES.into_iter().enumerate() {
        match mode {
            "legacy" => {
                fallback = Some(UnaryFallback::stage(&installed, "jira"));
                trust.approve("jira", &installed).unwrap();
            }
            "installed" => {
                fallback
                    .as_mut()
                    .expect("the legacy mode staged the probe")
                    .restore_current(&agent, &url);
                trust.approve("jira", &installed).unwrap();
            }
            _ => {}
        }
        let post = |action, body| transfer(&agent, &url, mode, action, body);
        let (status, copied) = post(
            "copy",
            json!({
                "operation_id":format!("{mode}-copy"),"source":{"connection_id":SOURCE,"native_id":COPY_ALIAS},
                "destination_connection":DESTINATION
            }),
        );
        assert_eq!(status, 201, "{mode} copy: {copied}");
        assert_eq!(copied["source"]["native_id"], COPY_ALIAS);
        assert_eq!(copied["destination"]["native_id"], destination_id);
        assert_eq!(copied["destination"]["connection_id"], DESTINATION);
        assert_eq!(copied["moved"], false);
        assert_eq!(jira_data.is_dir(), mode != "native");
        if mode == "installed" {
            fallback
                .as_ref()
                .expect("the legacy mode staged the probe")
                .assert_current_started(&agent, &url, "the current package handled the copy");
        }

        let mut move_body = json!({
            "operation_id":format!("{mode}-move"),"source":{"connection_id":SOURCE,"native_id":MOVE_ALIAS},
            "destination_connection":local_id
        });
        let (status, refusal) = post("move", move_body.clone());
        assert_eq!(status, 400, "{mode} unconfirmed move: {refusal}");
        assert!(refusal["error"].as_str().unwrap().contains("confirm=true"));
        assert_eq!(store.list_tickets().unwrap().len(), index);

        move_body["confirm"] = json!(true);
        let (status, partial) = post("move", move_body.clone());
        assert_eq!(status, 409, "{mode} partial move: {partial}");
        let error = partial["error"].as_str().unwrap();
        assert!(error.contains("retiring the source failed"), "{partial}");
        assert!(error.contains("retry the move with the same operation id"));
        assert_eq!(store.list_tickets().unwrap().len(), index + 1);

        let (status, moved) = post("move", move_body);
        assert_eq!(status, 200, "{mode} resumed move: {moved}");
        assert_eq!(moved["moved"], true);
        assert_eq!(moved["source"]["native_id"], MOVE_ALIAS);
        assert_eq!(moved["destination"]["connection_id"], local_id);
        let native_id = moved["destination"]["native_id"].as_str().unwrap();
        assert!(
            error.contains(&format!("{local_id}:{native_id}")),
            "{moved}"
        );
        let ticket = local.get(native_id).unwrap();
        assert_eq!(
            ticket.transferred_from.as_deref(),
            Some("transfer-source:synth-43")
        );
        assert_eq!(store.list_tickets().unwrap().len(), index + 1);

        if mode == "installed" {
            let previous = plugin_pid(&agent, &url, "jira");
            fs::write(
                installed.join("synthetic-revision"),
                b"new approved destination bytes",
            )
            .unwrap();
            trust.approve("jira", &installed).unwrap();
            let (status, copied) = post(
                "copy",
                json!({
                    "operation_id":"installed-destination-only",
                    "source":{"connection_id":local_id,"native_id":native_id},
                    "destination_connection":DESTINATION
                }),
            );
            assert_eq!(status, 201, "installed destination: {copied}");
            assert_eq!(copied["source"]["native_id"], native_id);
            assert_eq!(copied["destination"]["native_id"], "DEST-44");
            assert_eq!(copied["destination"]["connection_id"], DESTINATION);
            // HS2-PECPT1: a new PID, not a recreated live working directory, shows the
            // installed destination negotiated independently of the native Git source.
            assert_ne!(
                plugin_pid(&agent, &url, "jira"),
                previous,
                "the native source uses the newly approved destination process"
            );
        }
    }
    backend.join().unwrap();
}

fn transfer(agent: &ureq::Agent, url: &str, mode: &str, action: &str, body: Value) -> (u16, Value) {
    let started = Instant::now();
    let response = match agent
        .post(&format!("{url}/provider-transfers/{action}"))
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .answer_status()
        .send(&body.to_string())
    {
        Ok(response) => response,
        Err(error) => panic!(
            "{mode} {action} transport failed after {:?}: {error}",
            started.elapsed()
        ),
    };
    let status = response.status().as_u16();
    (
        status,
        serde_json::from_reader(response.into_body().into_reader()).unwrap(),
    )
}

fn serve_transfers(listener: &TcpListener, local_id: &str) {
    let credential = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
    let auth = ("authorization", credential.as_str());
    let empty = json!([]);
    let files = json!([{"id":"51","filename":UPLOAD_FILENAME,"created":"2026-01-01T00:00:00Z"}]);
    let snapshot = json!({"fields":{"attachment":files},"properties":{}}).to_string();
    let source_copy = attachment_issue_for("SYNTH-42", &files);
    let source_move = attachment_issue_for("SYNTH-43", &empty);
    let mut trashed: Value = serde_json::from_str(&source_move).unwrap();
    trashed["fields"]["labels"] = json!(["hotsheet-trash"]);

    for (mode, destination_id) in MODES {
        let installed = mode == "installed";
        let copy_input = format!("{SOURCE_ISSUES}/{COPY_ALIAS}");
        serve_detail(listener, auth, &copy_input, &source_copy);
        serve_read(listener, &copy_input, &snapshot, auth);
        let destination = format!("{DESTINATION_ISSUES}/{destination_id}");
        serve_create(
            listener,
            auth,
            &format!("{mode}-copy"),
            "transfer-source:synth-42",
            destination_id,
        );
        let source = if installed {
            format!("{SOURCE_ISSUES}/SYNTH-42")
        } else {
            copy_input
        };
        serve_read(listener, &source, &snapshot, auth);
        serve_read(
            listener,
            "/source/rest/api/3/attachment/content/51",
            PAYLOAD,
            auth,
        );
        let upload_id = serve_destination(
            listener,
            auth,
            &destination,
            destination_id,
            PAYLOAD.as_bytes(),
        );
        assert_eq!(upload_id, "51");

        let move_input = format!("{SOURCE_ISSUES}/{MOVE_ALIAS}");
        let retire = if installed {
            format!("{SOURCE_ISSUES}/SYNTH-43")
        } else {
            move_input.clone()
        };
        serve_detail(listener, auth, &move_input, &source_move);
        serve_read(listener, &retire, &source_move, auth);
        serve_retirement(listener, auth, &retire, "403 Forbidden");

        serve_detail(listener, auth, &move_input, &source_move);
        serve_read(listener, &retire, &source_move, auth);
        serve_retirement(listener, auth, &retire, "200 OK");
        serve_detail(listener, auth, &retire, &trashed.to_string());
    }
    serve_create(
        listener,
        auth,
        "installed-destination-only",
        &format!("{local_id}:"),
        "DEST-44",
    );
}

fn serve_detail(listener: &TcpListener, auth: (&str, &str), path: &str, issue: &str) {
    serve_read(listener, path, issue, auth);
    serve_read(listener, &format!("{path}/comment"), COMMENTS, auth);
}

fn serve_create(
    listener: &TcpListener,
    auth: (&str, &str),
    operation_id: &str,
    source: &str,
    native_id: &str,
) {
    serve_request(
        listener,
        "POST",
        "/destination/rest/api/3/search/jql",
        r#"{"issues":[],"isLast":true}"#,
        auth,
    );
    let (mut stream, _) = listener.accept().unwrap();
    let request = read_synthetic_request(&stream, auth).unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, DESTINATION_ISSUES);
    let draft: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(draft["fields"]["project"]["key"], "DEST");
    let description = &draft["fields"]["description"];
    let body = description.to_string();
    assert!(body.contains(operation_id), "{body}");
    assert!(body.contains(source), "{body}");
    respond_with_status(
        &mut stream,
        "201 Created",
        &json!({"key":native_id}).to_string(),
    );
    let mut issue: Value =
        serde_json::from_str(&attachment_issue_for(native_id, &json!([]))).unwrap();
    issue["fields"]["description"] = description.clone();
    serve_detail(
        listener,
        auth,
        &format!("{DESTINATION_ISSUES}/{native_id}"),
        &issue.to_string(),
    );
}

fn serve_retirement(listener: &TcpListener, auth: (&str, &str), path: &str, status: &str) {
    let (mut stream, _) = listener.accept().unwrap();
    let request = read_synthetic_request(&stream, auth).unwrap();
    assert_eq!(request.method, "PUT");
    assert_eq!(request.path, path);
    let patch: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(patch["fields"]["labels"], json!(["hotsheet-trash"]));
    assert!(patch["fields"].get("status").is_none(), "{patch}");
    respond_with_status(&mut stream, status, "{}");
}
