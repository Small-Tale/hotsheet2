//! HS2-5P32MR: normal assignment treats capability and remote target identity consistently.

use std::fs;
use std::net::TcpListener;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    JIRA_EMAIL, SECRET, TITLE, TOKEN, collection::install_unary_probe, read_synthetic_request,
    respond, respond_with_status, serve_read, stage_server, start_server,
};

const ASSIGNEE: &str = "synthetic-reviewer";
const GITHUB_ISSUE: &str = "/api/v3/repos/synthetic/project/issues/42";
const JIRA_ISSUE: &str = "/rest/api/3/issue/SYNTH-42";

#[test]
fn hs2_5p32mr_installed_assignment_sets_clears_and_refuses_unsupported_writes() {
    let fixture = tempfile::tempdir().expect("isolated assignment fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let connections = [
        json!({"id":"legacy-github","provider":"github","locator":"synthetic/project",
            "settings":{"api_base":format!("{base}/api/v3"),"credential":{"secret":"synthetic-server-key"}}}),
        json!({"id":"legacy-gitlab","provider":"gitlab","locator":"synthetic/project",
            "settings":{"api_base":base,"credential":{"secret":"synthetic-server-key"}}}),
        json!({"id":"legacy-jira","provider":"jira","locator":"SYNTH",
            "settings":{"base_url":base,"email":JIRA_EMAIL,"credential":{"secret":"synthetic-server-key"}}}),
    ]
    .into_iter()
    .map(|row| serde_json::from_value::<ProviderConnection>(row).unwrap())
    .collect::<Vec<_>>();
    ProviderConfigRegistry::for_store_in(&home, store.root())
        .unwrap()
        .save(&connections)
        .unwrap();
    let trust = TrustStore::new(&home);
    trust.approve("jira", &resources.join("jira")).unwrap();
    trust.approve("gitlab", &resources.join("gitlab")).unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&attempts);
    let fixture_http = std::thread::spawn(move || serve_assignments(&listener, &seen));
    let (_running, url) = start_server(&server, store.root(), &home, root);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let request = |provider: &str, id: &str| {
        agent
            .post(&format!(
                "{url}/providers/legacy-{provider}/tickets/{id}/assign"
            ))
            .set("x-hotsheet-secret", SECRET)
            .set("content-type", "application/json")
    };
    let assign = |provider: &str, id: &str, assignees: &[&str], expected| {
        let response = request(provider, id)
            .send_string(&json!({"assignees":assignees}).to_string())
            .expect("provider policy allows this assignment");
        let ticket: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert_eq!(ticket["qualified_id"], format!("legacy-{provider}:{id}"));
        assert_eq!(ticket["title"], TITLE);
        assert_eq!(ticket["assignees"], json!(assignees));
        assert_eq!(attempts.load(Ordering::SeqCst), expected);
        ticket
    };
    let refuse = |provider: &str, id: &str, draft: Value, capability: &str, expected| {
        let Err(ureq::Error::Status(409, response)) =
            request(provider, id).send_string(&draft.to_string())
        else {
            panic!("the provider should explicitly refuse {capability}");
        };
        let body: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert!(
            body["error"].as_str().unwrap().contains(capability),
            "{body}"
        );
        assert_eq!(attempts.load(Ordering::SeqCst), expected);
    };

    let data = home.join(hotsheet_plugin_host::PLUGIN_DATA_DIR);
    let github_data = data.join("github");
    let native = assign("github", "42", &[ASSIGNEE], 1);
    assert!(!github_data.exists(), "unapproved package stays native");
    let installed = resources.join("github");
    let current = root.join("current-github");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "github");
    trust.approve("github", &installed).unwrap();
    assert_eq!(assign("github", "42", &[ASSIGNEE], 2), native);
    assert!(
        github_data.is_dir(),
        "legacy package reached capability check"
    );
    fs::remove_dir(&github_data).unwrap();
    fs::rename(&installed, root.join("legacy-github")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("github", &installed).unwrap();

    let review = json!({"reviews":[{"who":"synthetic-reviewer","kind":"review"}]});
    refuse("github", "42", review.clone(), "review_requests", 2);
    assert_eq!(assign("github", "42", &[ASSIGNEE], 3), native);
    assign("github", "42", &[], 4);
    assert!(
        github_data.is_dir(),
        "approved GitHub handled assign and clear"
    );

    refuse("jira", "SYNTH-42", review, "review_requests", 4);
    refuse(
        "jira",
        "SYNTH-42",
        json!({"assignees":[ASSIGNEE,"synthetic-second"]}),
        "multiple assignees",
        4,
    );
    assign("jira", "SYNTH-42", &[ASSIGNEE], 5);
    assign("jira", "SYNTH-42", &[], 6);
    assert!(
        data.join("jira").is_dir(),
        "approved Jira handled assign and clear"
    );

    refuse(
        "gitlab",
        "42",
        json!({"assignees":[ASSIGNEE]}),
        "assignment requires provider-native numeric user ids",
        6,
    );
    fixture_http
        .join()
        .expect("the exact expected assignment exchanges");
}

fn serve_assignments(listener: &TcpListener, attempts: &AtomicUsize) {
    let bearer = format!("Bearer {TOKEN}");
    let github_auth = ("authorization", bearer.as_str());
    for assignees in [&[ASSIGNEE][..], &[ASSIGNEE], &[ASSIGNEE], &[]] {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, github_auth).unwrap();
        assert_eq!(request.method, "PATCH");
        assert_eq!(request.path, GITHUB_ISSUE);
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body, json!({"assignees":assignees}));
        attempts.fetch_add(1, Ordering::SeqCst);
        respond(
            &mut stream,
            &json!({
                "number":42,"title":TITLE,"state":"open",
                "html_url":"https://github.example.invalid/synthetic/project/issues/42",
                "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
                "labels":[],"assignees":assignees.iter().map(|id| json!({"login":id})).collect::<Vec<_>>()
            })
            .to_string(),
        );
    }

    let basic = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
    let jira_auth = ("authorization", basic.as_str());
    for assignee in [json!({"accountId":ASSIGNEE}), Value::Null] {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_synthetic_request(&stream, jira_auth).unwrap();
        assert_eq!(request.method, "PUT");
        assert_eq!(request.path, JIRA_ISSUE);
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body, json!({"fields":{"assignee":assignee}}));
        attempts.fetch_add(1, Ordering::SeqCst);
        respond_with_status(&mut stream, "204 No Content", "");
        let issue = json!({"key":"SYNTH-42","fields":{
            "summary":TITLE,"status":{"statusCategory":{"key":"new"}},
            "issuetype":{"name":"Task"},"labels":[],"assignee":assignee,
            "created":"2026-01-01T00:00:00Z","updated":"2026-01-01T00:01:00Z"
        }});
        serve_read(listener, JIRA_ISSUE, &issue.to_string(), jira_auth);
        serve_read(
            listener,
            &format!("{JIRA_ISSUE}/comment"),
            r#"{"total":0,"comments":[]}"#,
            jira_auth,
        );
    }
}
