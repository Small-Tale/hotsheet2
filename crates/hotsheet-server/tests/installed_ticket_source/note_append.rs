//! HS2-5P32MR: compound provider edits retain the field and feedback-note contracts.

use std::fs;
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use crate::AnswerStatus as _;

use super::{
    GITLAB_AUTH, SECRET, collection::install_unary_probe, read_synthetic_request,
    register_gitlab_checkout, respond, serve_read, serve_startup_gitlab_trash_scan, stage_server,
    start_server,
};

const CONNECTION: &str = "synthetic-legacy-note-timing";
const ISSUE: &str = "/projects/synthetic%2Fproject/issues/42";
const NOTES: &str = "/projects/synthetic%2Fproject/issues/42/notes";
const TIME: &str = "2026-01-01T00:00:00Z";
const TITLE: &str = "Synthetic compound edit";
const NOTE: &str = "Synthetic answer";
const REQUEST_NOTE: &str = "Synthetic request\n\n<!-- hotsheet-note-id:01ARZ3NDEKTSV4RRFFQ69G5FAV -->\n<!-- hotsheet-feedback-request -->";

#[test]
fn hs2_5p32mr_installed_note_appends_preserve_combined_update_and_feedback_validation() {
    let fixture = tempfile::tempdir().expect("isolated compound edit fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION, "provider":"gitlab", "locator":"synthetic/project",
        "settings":{
            "api_base":format!("http://{}", listener.local_addr().unwrap()),
            "credential":{"secret":"synthetic-server-key"}
        }
    }))
    .unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    config.save(&[connection]).unwrap();
    let checkout = register_gitlab_checkout(&home, root, &config, CONNECTION);
    let (scan_ready, startup_scan) = mpsc::channel();
    let fixture_http = std::thread::spawn(move || {
        serve_startup_gitlab_trash_scan(&listener, scan_ready);
        serve_compound_updates(&listener);
    });
    let (_running, url) = start_server(&server, store.root(), &home, root);
    startup_scan
        .recv_timeout(Duration::from_secs(60))
        .expect("background startup Trash query finished");
    let agent = crate::test_agent(Duration::from_secs(30));
    let request = |path: &str| {
        agent
            .patch(&format!("{url}{path}"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
    };
    let draft = |token: &str, response_to: &str| {
        json!({
            "title":TITLE, "expected_token":token, "note":NOTE,
            "note_kind":"regular", "note_confidence":93, "response_to":response_to
        })
        .to_string()
    };
    let successful_update = |path: &str| {
        let response = request(path)
            .send(&draft(TIME, "41"))
            .expect("qualified compound update");
        assert!(
            hotsheet_http::header(&response, "Server-Timing")
                .unwrap()
                .contains("provider_write;dur="),
            "the combined update reports provider timing"
        );
        let ticket: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
        assert_eq!(ticket["qualified_id"], format!("{CONNECTION}:42"));
        assert_eq!(ticket["title"], TITLE);
        assert_eq!(ticket["notes"][0]["id"], "41");
        let mut appended = ticket["notes"][1].clone();
        assert_eq!(appended["id"], "43");
        assert_eq!(appended["text"], NOTE);
        assert_eq!(appended["kind"], "regular");
        assert_eq!(appended["kind_explicit"], true);
        assert_eq!(appended["confidence"], 93);
        assert_eq!(appended["response_to"], "41");
        assert!(
            appended
                .as_object_mut()
                .unwrap()
                .remove("hotsheet_note_id")
                .is_some()
        );
        (ticket, appended)
    };
    let bad_link = |path: &str| {
        let response = request(path)
            .answer_status()
            .send(&draft(TIME, "99"))
            .unwrap_or_else(|error| {
                panic!("an absent feedback target must return an HTTP error at {path}: {error}")
            });
        let status = response.status();
        assert!(
            status.as_u16() >= 400,
            "an absent feedback target must return an HTTP error at {path}"
        );
        let error = crate::json_body(response);
        assert_eq!(status, 400, "{path} returned {error}");
        assert!(
            error["error"]
                .as_str()
                .unwrap()
                .contains("response_to must name")
        );
        // GitLab keeps the issue token across note changes, so the client relies on this code to
        // re-read a ticket whose request was deleted remotely (HS2-0HV47E).
        assert_eq!(
            error["code"], "invalid_response_target",
            "{path} returned {error}"
        );
        error
    };

    let standalone = format!("/providers/{CONNECTION}/tickets/42");
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let (_, native_note) = successful_update(&standalone);
    let native_link_error = bad_link(&standalone);
    assert!(!data.exists(), "an unapproved package remains native");
    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "gitlab");
    let trust = TrustStore::new(&home);
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(
        successful_update(&standalone).1,
        native_note,
        "timing plus notes alone still selects native mutation"
    );
    assert!(
        data.is_dir(),
        "legacy package reached capability negotiation"
    );
    fs::remove_dir_all(&data).unwrap();
    fs::rename(&installed, root.join("legacy-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("gitlab", &installed).unwrap();

    let checkout = format!("/checkouts/{checkout}/tickets/{CONNECTION}:42");
    let stale = crate::refused(
        request(&checkout)
            .answer_status()
            .send(&draft("stale", "41")),
        409,
        "a stale field update must refuse the entire request",
    );
    assert_eq!(stale["code"], "ticket_changed");
    let (ticket, note) = successful_update(&checkout);
    assert_eq!(ticket["store"], CONNECTION);
    assert_eq!(note, native_note);
    assert_eq!(bad_link(&checkout), native_link_error);
    assert!(data.is_dir(), "the approved runtime handled compound edits");
    fixture_http.join().expect("exact field and note exchanges");
}

fn issue(title: &str) -> String {
    json!({
        "iid":42, "title":title, "state":"opened",
        "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
        "created_at":TIME, "updated_at":TIME, "labels":[], "assignees":[]
    })
    .to_string()
}

fn note_row(id: u32, body: &str) -> Value {
    json!({"id":id, "body":body, "created_at":TIME, "system":false})
}

fn serve_compound_updates(listener: &TcpListener) {
    let existing = note_row(41, REQUEST_NOTE);
    let initial = issue("Synthetic original title");
    let updated = issue(TITLE);
    for outcome in ["append", "invalid", "append", "stale", "append", "invalid"] {
        serve_read(listener, ISSUE, &initial, GITLAB_AUTH);
        if outcome == "stale" {
            continue;
        }
        let (mut write, _) = listener.accept().unwrap();
        let update = read_synthetic_request(&write, GITLAB_AUTH).unwrap();
        assert_eq!(
            (update.method.as_str(), update.path.as_str()),
            ("PUT", ISSUE)
        );
        let body: Value = serde_json::from_slice(&update.body).unwrap();
        assert_eq!(body["title"], TITLE);
        respond(&mut write, &updated);

        let previous_notes = json!([existing]).to_string();
        serve_read(listener, NOTES, &previous_notes, GITLAB_AUTH);
        serve_read(listener, ISSUE, &updated, GITLAB_AUTH);
        serve_read(listener, NOTES, &previous_notes, GITLAB_AUTH);
        if outcome == "invalid" {
            continue;
        }
        let (mut write, _) = listener.accept().unwrap();
        let note = read_synthetic_request(&write, GITLAB_AUTH).unwrap();
        assert_eq!((note.method.as_str(), note.path.as_str()), ("POST", NOTES));
        let draft: Value = serde_json::from_slice(&note.body).unwrap();
        let body = draft["body"].as_str().unwrap();
        assert!(body.starts_with(NOTE));
        assert!(body.contains("Confidence: 93%"));
        let appended = note_row(43, body);
        respond(&mut write, &appended.to_string());
        serve_read(listener, ISSUE, &updated, GITLAB_AUTH);
        serve_read(
            listener,
            NOTES,
            &json!([existing, appended]).to_string(),
            GITLAB_AUTH,
        );
    }
}
