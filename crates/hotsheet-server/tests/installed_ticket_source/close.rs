//! HS2-5P32MR: approved close routes keep provider reasons and host completion checks.

use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    GITLAB_AUTH, JIRA_EMAIL, SECRET, TITLE, TOKEN, collection::install_unary_probe,
    read_synthetic_request, register_gitlab_checkout, respond, respond_with_status, serve_read,
    serve_startup_gitlab_trash_scan, stage_server, start_server,
};

const GITHUB: &str = "legacy-github";
const GITLAB: &str = "legacy-gitlab";
const GITHUB_ISSUE: &str = "/api/v3/repos/synthetic/project/issues/42";
const GITLAB_ISSUE: &str = "/projects/synthetic%2Fproject/issues/42";
const DUPLICATE: &str = "legacy-github:41";
const CLOSE_DRAFT: &str = r#"{"reason":"completed"}"#;

#[test]
fn hs2_5p32mr_installed_closes_preserve_qualification_completion_and_errors() {
    let fixture = tempfile::tempdir().expect("isolated close fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let github_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let gitlab_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let github_base = format!("http://{}", github_listener.local_addr().unwrap());
    let gitlab_base = format!("http://{}", gitlab_listener.local_addr().unwrap());
    let mut connections = [
        (GITHUB, "github", format!("{github_base}/api/v3")),
        (GITLAB, "gitlab", gitlab_base),
    ]
    .into_iter()
    .map(|(id, kind, endpoint)| {
        serde_json::from_value::<ProviderConnection>(json!({
            "id":id,"provider":kind,"locator":"synthetic/project",
            "settings":{"api_base":endpoint,"credential":{"secret":"synthetic-server-key"}}
        }))
        .unwrap()
    })
    .collect::<Vec<_>>();
    connections.push(serde_json::from_value(json!({
        "id":"legacy-jira","provider":"jira","locator":"SYNTH",
        "settings":{"base_url":github_base,"email":JIRA_EMAIL,"credential":{"secret":"synthetic-server-key"}}
    })).unwrap());
    config.save(&connections).unwrap();
    let trust = TrustStore::new(&home);
    trust.approve("github", &resources.join("github")).unwrap();
    trust.approve("jira", &resources.join("jira")).unwrap();
    let checkout_id = register_gitlab_checkout(&home, root, &config, GITLAB);
    let github_http = std::thread::spawn(move || serve_github_close(&github_listener));
    let (scan_ready, startup_scan) = mpsc::channel();
    let gitlab_http = std::thread::spawn(move || {
        serve_startup_gitlab_trash_scan(&gitlab_listener, scan_ready);
        serve_gitlab_closes(&gitlab_listener);
    });
    let (_running, url) = start_server(&server, store.root(), &home, root);
    startup_scan
        .recv_timeout(Duration::from_secs(60))
        .expect("finish the background GitLab Trash query");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let post = |path: &str| {
        agent
            .post(&format!("{url}{path}"))
            .set("x-hotsheet-secret", SECRET)
            .set("content-type", "application/json")
    };
    let github = format!("/providers/{GITHUB}/tickets/42/close");
    let refused = post(&github)
        .send_string(r#"{"reason":"completed","actor":{"role":"ai","id":"synthetic-worker"}}"#);
    let Err(ureq::Error::Status(_, refused)) = refused else {
        panic!("an AI completion without confidence must fail before closing");
    };
    let refused: Value = serde_json::from_reader(refused.into_reader()).unwrap();
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("confidence_required"),
        "{refused}"
    );
    let closed = post(&github)
        .send_string(&json!({"reason":"duplicate","duplicate_of":DUPLICATE}).to_string())
        .expect("approved GitHub close");
    let ticket: Value = serde_json::from_reader(closed.into_reader()).unwrap();
    assert_eq!(ticket["qualified_id"], format!("{GITHUB}:42"));
    assert_eq!(ticket["status"], "completed");
    assert_eq!(ticket["close_reason"], "duplicate");
    assert_eq!(ticket["duplicate_of"], DUPLICATE);
    assert_eq!(ticket["tags"], json!(["fixture"]));
    let data = home.join(hotsheet_plugin_host::PLUGIN_DATA_DIR);
    assert!(
        data.join("github").is_dir(),
        "GitHub used the approved runtime"
    );

    let Err(ureq::Error::Status(409, unsupported)) =
        post("/providers/legacy-jira/tickets/SYNTH-42/close")
            .send_string(r#"{"reason":"not_planned"}"#)
    else {
        panic!("Jira keeps its explicit unsupported close outcome");
    };
    let unsupported: Value = serde_json::from_reader(unsupported.into_reader()).unwrap();
    assert!(
        unsupported["error"]
            .as_str()
            .unwrap()
            .contains("close transitions require project workflow mapping")
    );

    let gitlab = format!("/checkouts/{checkout_id}/tickets/{GITLAB}:42/close");
    let request = || post(&gitlab);
    let close = || {
        let response = request()
            .send_string(CLOSE_DRAFT)
            .expect("GitLab checkout close");
        let response: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert_eq!(response["store"], GITLAB);
        assert_eq!(response["qualified_id"], format!("{GITLAB}:42"));
        assert_eq!(response["title"], TITLE);
        assert_eq!(response["status"], "completed");
        response
    };
    let native = close();
    let data = data.join("gitlab");
    assert!(!data.exists(), "unapproved GitLab remains native");
    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "gitlab");
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(
        close(),
        native,
        "a legacy package without Close stays native"
    );
    assert!(data.is_dir(), "legacy package reached its capability check");
    fs::remove_dir(&data).unwrap();
    fs::rename(&installed, root.join("old-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(
        close(),
        native,
        "approved checkout close preserves its result"
    );
    assert!(data.is_dir(), "GitLab used the approved runtime");

    let Err(ureq::Error::Status(429, refused)) = request().send_string(CLOSE_DRAFT) else {
        panic!("GitLab close rejection must return its typed error");
    };
    assert_eq!(refused.header("Retry-After"), Some("17"));
    let refused: Value = serde_json::from_reader(refused.into_reader()).unwrap();
    assert_eq!(refused["code"], "provider_rate_limited");
    assert!(
        refused["error"].as_str().unwrap().contains("17s"),
        "{refused}"
    );
    github_http
        .join()
        .expect("the exact GitHub close exchanges");
    gitlab_http
        .join()
        .expect("the exact GitLab close exchanges");
}

#[test]
fn hs2_42343n_duplicate_targets_keep_the_canonical_id_across_package_modes() {
    let fixture = tempfile::tempdir().expect("isolated reference fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    config
        .save(&[serde_json::from_value(json!({
            "id": GITLAB, "provider": "gitlab", "locator": "synthetic/project",
            "settings": {
                "api_base": format!("http://{}", listener.local_addr().unwrap()),
                "credential": {"secret": "synthetic-server-key"}
            },
        }))
        .unwrap()])
        .unwrap();
    let project = register_gitlab_checkout(&home, root, &config, GITLAB);
    let (scan_ready, startup_scan) = mpsc::channel();
    let backend = std::thread::spawn(move || {
        serve_startup_gitlab_trash_scan(&listener, scan_ready);
        let canonical = json!({
            "iid": 42, "title": TITLE, "state": "opened",
            "web_url": "https://gitlab.example.invalid/synthetic/project/-/issues/42",
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:01:00Z",
            "labels": [], "assignees": [],
        })
        .to_string();
        let alias = "/projects/synthetic%2Fproject/issues/0042";
        let unrelated = "/projects/synthetic%2Fproject/issues/0087";
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_synthetic_request(&stream, GITLAB_AUTH).unwrap();
            assert_eq!(request.method, "GET");
            assert_eq!(request.path, "/projects/synthetic%2Fproject/issues/9999");
            respond_with_status(&mut stream, "404 Not Found", r#"{"message":"missing"}"#);
            serve_read(&listener, unrelated, &canonical, GITLAB_AUTH);
            serve_read(&listener, &format!("{unrelated}/notes"), "[]", GITLAB_AUTH);
            serve_read(&listener, alias, &canonical, GITLAB_AUTH);
            serve_read(&listener, &format!("{alias}/notes"), "[]", GITLAB_AUTH);
        }
    });
    let (_running, url) = start_server(&server, store.root(), &home, root);
    startup_scan.recv_timeout(Duration::from_secs(60)).unwrap();
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(25))
        .build();
    let post = |path: &str| {
        agent
            .post(&format!("{url}{path}"))
            .set("x-hotsheet-secret", SECRET)
            .set("content-type", "application/json")
    };
    let exercise = || {
        let created = post("/tickets")
            .send_string(r#"{"title":"Synthetic duplicate candidate","category":"issue"}"#)
            .expect("create a local ticket to close");
        let created: Value = serde_json::from_reader(created.into_reader()).unwrap();
        let local = created["id"].as_str().unwrap();
        let close = |connection_id: &str, native_id: &str| {
            let draft = json!({
                "reason": "duplicate",
                "duplicate_of": {"project_id": project, "connection_id": connection_id, "native_id": native_id}
            });
            let response =
                match post(&format!("/tickets/{local}/close")).send_string(&draft.to_string()) {
                    Ok(response) | Err(ureq::Error::Status(_, response)) => response,
                    Err(error) => panic!("close transport failed: {error}"),
                };
            let status = response.status();
            let body: Value = serde_json::from_reader(response.into_reader()).unwrap();
            (status, body)
        };
        let refusals = [
            ("unlinked", "0042", 404, "ticket source"),
            (GITLAB, "invalid", 409, "invalid native id"),
            (GITLAB, "9999", 409, "not found"),
            (GITLAB, "0087", 409, "unrelated native id"),
        ]
        .map(|(connection_id, id, status, diagnostic)| {
            let (actual, response) = close(connection_id, id);
            assert_eq!(actual, status, "target {connection_id}:{id}");
            assert!(
                response["error"].as_str().unwrap().contains(diagnostic),
                "{response}"
            );
            response
        });
        let (status, closed) = close(GITLAB, "0042");
        assert_eq!(status, 200, "the provider accepts the alias");
        assert_eq!(closed["duplicate_of"], format!("@{project}/{GITLAB}:42"));
        assert_eq!(closed["close_reason"], "duplicate");
        refusals
    };

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let installed = resources.join("gitlab");
    let current = root.join("current-gitlab");
    let trust = TrustStore::new(&home);
    let native = exercise();
    assert!(!data.exists(), "unapproved package stays native");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "gitlab");
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(
        exercise(),
        native,
        "legacy capability preserves native lookup"
    );
    assert!(
        data.is_dir(),
        "legacy installed package reached capability negotiation"
    );
    fs::remove_dir(&data).unwrap();
    fs::rename(&installed, root.join("legacy-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("gitlab", &installed).unwrap();
    assert_eq!(
        exercise(),
        native,
        "current package retains the same typed refusals"
    );
    assert!(
        data.is_dir(),
        "current installed package handled the qualified lookup"
    );
    backend.join().unwrap();
}

fn serve_github_close(listener: &TcpListener) {
    let bearer = format!("Bearer {TOKEN}");
    let auth = ("authorization", bearer.as_str());
    let open = json!({"number":42,"title":TITLE,"state":"open",
        "html_url":"https://github.example.invalid/synthetic/project/issues/42",
        "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
        "labels":[{"name":"category:task"},{"name":"priority:high"},{"name":"fixture"}],
        "assignees":[]});
    serve_read(listener, GITHUB_ISSUE, &open.to_string(), auth);
    serve_read(listener, &format!("{GITHUB_ISSUE}/comments"), "[]", auth);
    serve_read(listener, GITHUB_ISSUE, &open.to_string(), auth);
    let (mut stream, _) = listener.accept().unwrap();
    let request = read_synthetic_request(&stream, auth).unwrap();
    assert_eq!(request.method, "PATCH");
    assert_eq!(request.path, GITHUB_ISSUE);
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    let labels = [
        "category:task",
        "closed:duplicate",
        "duplicate-of:legacy-github:41",
        "fixture",
        "priority:high",
    ];
    assert_eq!(
        body,
        json!({"state":"closed","state_reason":"not_planned","labels":labels})
    );
    let mut closed = open;
    closed["state"] = json!("closed");
    closed["state_reason"] = json!("not_planned");
    closed["labels"] = json!(labels.map(|label| json!({"name":label})));
    respond(&mut stream, &closed.to_string());
}

fn serve_gitlab_closes(listener: &TcpListener) {
    for attempt in 0..4 {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, GITLAB_AUTH).unwrap();
        assert_eq!(request.method, "PUT");
        assert_eq!(request.path, GITLAB_ISSUE);
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body, json!({"state_event":"close"}));
        if attempt == 3 {
            stream.write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 17\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ).unwrap();
        } else {
            respond(
                &mut stream,
                &json!({"iid":42,"title":TITLE,"state":"closed",
                    "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
                    "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
                    "labels":[],"assignees":[]})
                .to_string(),
            );
        }
    }
}
