//! HS2-2RZVFF: desktop resources and management exercise the same live supervisor.

use std::{fs, net::TcpListener, time::Duration};

use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    AnswerStatus, SECRET, TOKEN, read_synthetic_request, respond, serve_read, stage_server,
    start_server_in_layout, test_agent,
};

pub(super) const ROTATED_TOKEN: &str = "synthetic-rotated-token";
const TITLE: &str = "Synthetic shared host issue";
const ISSUE: &str = "/projects/synthetic%2Fproject/issues/42";

#[test]
fn hs2_2rzvff_desktop_dispatch_status_and_retrust_share_the_provider_process() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let (binary, resources) = stage_server(root);
    let desktop = root.join("Fixture.app/Contents/Resources/ticket-sources");
    fs::create_dir_all(desktop.parent().unwrap()).unwrap();
    fs::rename(&resources, &desktop).unwrap();
    let snapshot = root.join(binary.file_name().unwrap());
    fs::rename(&binary, &snapshot).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mut connection: ProviderConnection = serde_json::from_value(json!({
        "id":"shared-gitlab","provider":"gitlab","locator":"synthetic/project",
        "settings":{"api_base":base,"credential":{"secret":"synthetic-server-key"}}
    }))
    .unwrap();
    config.save(std::slice::from_ref(&connection)).unwrap();
    let fixture_http = std::thread::spawn(move || provider_requests(listener));

    let (mut server, url) =
        start_server_in_layout(&snapshot, store.root(), &home, root, false, Some(&desktop));
    let agent = test_agent(Duration::from_secs(30));
    let list_url = format!("{url}/plugins");
    for unauthenticated in [
        agent.get(&list_url).answer_status().call(),
        agent
            .post(&format!("{list_url}/gitlab/trust"))
            .answer_status()
            .send_empty(),
    ] {
        assert_eq!(unauthenticated.unwrap().status(), 401);
    }
    let list = || {
        let reply = agent
            .get(&list_url)
            .header("x-hotsheet-secret", SECRET)
            .call()
            .unwrap();
        let body: Value = serde_json::from_reader(reply.into_body().into_reader()).unwrap();
        assert_eq!(body["plugins"].as_array().unwrap().len(), 3);
        body["plugins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "gitlab")
            .unwrap()
            .clone()
    };
    let get_json = |path: &str| {
        let reply = agent
            .get(&format!("{url}{path}"))
            .header("x-hotsheet-secret", SECRET)
            .call()
            .unwrap();
        serde_json::from_reader::<_, Value>(reply.into_body().into_reader()).unwrap()
    };
    let post = |path: &str, body: &Value| {
        agent
            .post(&format!("{list_url}/gitlab/{path}"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .answer_status()
            .send(&body.to_string())
            .unwrap()
    };

    let original = list();
    assert_eq!(original["packaged"], true);
    assert_eq!(original["trust"], "unapproved");
    assert_eq!(original["status"]["state"], "stopped");
    assert!(
        original["disclosure"]
            .as_str()
            .unwrap()
            .contains("runs as a separate program")
    );
    assert_eq!(post("verify", &json!({})).status(), 403);
    let marker = desktop.join("gitlab").join("review-marker");
    fs::write(&marker, "new synthetic package bytes").unwrap();
    assert_eq!(
        post("trust", &json!({"digest":original["digest"]})).status(),
        409
    );
    assert_eq!(list()["trust"], "unapproved");
    let current = list();
    assert_ne!(current["digest"], original["digest"]);

    // HS2-WFNQKA: follow the change events the real-time channels mirror.
    let get = |uri: String| std::future::ready(get_json(&uri));
    let before_trust = super::feed(crate::change_feed::mark(get));
    assert_eq!(
        post("trust", &json!({"digest":current["digest"]})).status(),
        204
    );
    let (replay, _) = super::feed(crate::change_feed::since(get, &before_trust));
    assert!(replay.iter().any(|event| {
        event["kind"] == "code_plugins_changed" && event["store"] == "" && event["id"] == ""
    }));
    assert_eq!(list()["trust"], "trusted");

    let verify = post("verify", &json!({}));
    assert_eq!(verify.status(), 200);
    let report: Value = serde_json::from_reader(verify.into_body().into_reader()).unwrap();
    assert_eq!(report["issues"], json!([]));
    let notes = report["notes"].to_string();
    assert!(
        notes.contains("speaks json") && notes.contains("speaks protobuf"),
        "{notes}"
    );
    assert!(!home.join(hotsheet_plugin_host::PLUGIN_DATA_DIR).exists());

    let detail = "/providers/shared-gitlab/tickets/42";
    assert_eq!(get_json(detail)["qualified_id"], "shared-gitlab:42");
    let active = list()["status"].clone();
    assert_eq!(active["state"], "running");
    assert_eq!(get_json(detail)["title"], TITLE);
    assert_eq!(
        list()["status"],
        active,
        "the second request reuses the process"
    );

    // Re-approval of changed package bytes happens headlessly, without any
    // change in connection settings or in the executable manifest.
    fs::write(&marker, "second synthetic package revision").unwrap();
    assert_eq!(list()["trust"], "changed");
    assert_eq!(post("verify", &json!({})).status(), 409);
    hotsheet_plugin_host::TrustStore::new(&home)
        .approve("gitlab", &desktop.join("gitlab"))
        .unwrap();
    assert_eq!(get_json(detail)["title"], TITLE);
    let revised = list()["status"].clone();
    assert_eq!(revised["state"], "running");
    assert_ne!(revised["pid"], active["pid"]);
    assert!(!hotsheet_process_journal::process_liveness::pid_alive(
        active["pid"].as_u64().unwrap() as u32
    ));

    connection.settings["api_base"] = format!("{base}/next").into();
    connection.settings["credential"]["secret"] = "synthetic-rotated-key".into();
    config.save(&[connection]).unwrap();
    let update = agent
        .patch(&format!("{url}{detail}"))
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .send(r#"{"title":"Updated synthetic issue"}"#)
        .unwrap();
    let updated: Value = serde_json::from_reader(update.into_body().into_reader()).unwrap();
    assert_eq!(updated["qualified_id"], "shared-gitlab:42");
    assert_eq!(updated["title"], "Updated synthetic issue");
    let replaced = list()["status"].clone();
    assert_eq!(replaced["state"], "running");
    assert_ne!(replaced["pid"], revised["pid"]);
    assert!(!hotsheet_process_journal::process_liveness::pid_alive(
        revised["pid"].as_u64().unwrap() as u32
    ));
    assert_eq!(post("reset-circuit", &json!({})).status(), 204);
    assert_eq!(
        list()["status"],
        replaced,
        "reset does not stop a healthy process"
    );

    drop(server.0.stdin.take());
    assert!(server.0.wait().unwrap().success());
    assert!(!hotsheet_process_journal::process_liveness::pid_alive(
        replaced["pid"].as_u64().unwrap() as u32
    ));
    fixture_http.join().unwrap();
}

fn provider_requests(listener: TcpListener) {
    let issue = |title: &str| {
        json!({
            "iid":42,"title":title,"state":"opened",
            "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
            "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
            "labels":[],"assignees":[]
        })
        .to_string()
    };
    for _ in 0..3 {
        serve_read(&listener, ISSUE, &issue(TITLE), ("private-token", TOKEN));
        serve_read(
            &listener,
            &format!("{ISSUE}/notes"),
            "[]",
            ("private-token", TOKEN),
        );
    }
    let updated_path = format!("/next{ISSUE}");
    let auth = ("private-token", ROTATED_TOKEN);
    serve_read(&listener, &updated_path, &issue(TITLE), auth);
    let (mut stream, _) = listener.accept().unwrap();
    let request = read_synthetic_request(&stream, auth).unwrap();
    assert_eq!(request.method, "PUT");
    assert_eq!(request.path, updated_path);
    let payload: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(payload["title"], "Updated synthetic issue");
    respond(&mut stream, &issue("Updated synthetic issue"));
}
