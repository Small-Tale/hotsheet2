//! HS2-5P32MR: refresh and source ownership stay in the host before GitHub RPC.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    SECRET, TITLE, assert_no_new_launch, check_detail, plugin_pid, plugin_status,
    read_synthetic_request, respond, respond_with_status, serve_read, stage_server, start_server,
    workspace_bin,
};

const APP_REF: &str = "synthetic-github-app";
const CLIENT_ID: &str = "Iv1synthetic5p32mr";
const REFRESH: &str = "synthetic-github-refresh";
const RENEWED: &str = "synthetic-github-renewed";
const CREATE_TOKEN: &str = "synthetic-github-create-token";
const CREATE_BODY: &str = "Synthetic GitHub creation";

#[test]
fn hs2_5p32mr_installed_github_detail_refreshes_before_start_and_rechecks_source() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let (server, resources) = stage_server(root);
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let config =
        ProviderConfigRegistry::for_store_in(&home, store.root()).expect("fixture registry");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind synthetic GitHub");
    let origin = format!(
        "http://{}",
        listener.local_addr().expect("GitHub fixture address")
    );
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id": "legacy-github", "provider": "github", "locator": "synthetic/project",
        "settings": {"api_base": format!("{origin}/api/v3"), "credential": {"secret": APP_REF}}
    }))
    .expect("existing GitHub connection");
    config
        .save(&[connection])
        .expect("seed explicit fixture home");
    TrustStore::new(&home)
        .approve("github", &resources.join("github"))
        .expect("approve exact fixture bytes");
    seed_expired_bundle(&home, &origin);
    let fixture_http = std::thread::spawn(move || serve_github(listener, config));

    let (_server, url) = start_server(&server, store.root(), &home, root);
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("github");
    check_detail(&url, "legacy-github", "42");
    assert!(
        data.is_dir(),
        "renewed token reached the approved packaged subprocess"
    );
    // The next request opens a new process with the persisted fresh token and no refresh.
    check_detail(&url, "legacy-github", "42");

    // HS2-PECPT1: the running provider's PID, not a removed and recreated data directory
    // (its live working directory, which Windows cannot delete), witnesses each launch.
    let agent = crate::test_agent(Duration::from_secs(30));
    let renewed = plugin_pid(&agent, &url, "github");
    seed_expired_bundle(&home, &origin);
    let response = agent
        .post(&format!("{url}/providers/legacy-github/tickets"))
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .send(
            &json!({
                "title":TITLE,"details":CREATE_BODY,"category":"task","priority":"high",
                "tags":["fixture"]
            })
            .to_string(),
        )
        .expect("approved creation after refresh");
    assert_eq!(response.status(), 201);
    let created: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
    assert_eq!(created["qualified_id"], "legacy-github:43");
    assert_eq!(created["title"], TITLE);
    assert_eq!(created["details"], CREATE_BODY);
    assert_eq!(created["priority"], "high");
    assert_eq!(created["tags"], json!(["fixture"]));
    assert_ne!(
        plugin_pid(&agent, &url, "github"),
        renewed,
        "the refreshed credential reached the create package"
    );

    let created = plugin_status(&agent, &url, "github");
    seed_expired_bundle(&home, &origin);
    let error = agent
        .get(&format!("{url}/providers/legacy-github/tickets/42"))
        .header("x-hotsheet-secret", SECRET)
        .call()
        .expect_err("source changed during the synthetic refresh");
    assert!(
        matches!(error, ureq::Error::StatusCode(409)),
        "the source proof rejects the refresh"
    );
    assert_no_new_launch(
        &created,
        &plugin_status(&agent, &url, "github"),
        "source drift prevents provider startup",
    );
    fixture_http.join().expect("synthetic GitHub exchanges");
}

fn seed_expired_bundle(home: &Path, origin: &str) {
    let mut cli = Command::new(workspace_bin::path("hotsheet-cli"));
    let mut child = cli
        .current_dir(home)
        .args(["--test-fixture-credentials", "key", "set", APP_REF])
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .env_remove("HOTSHEET_API_KEY_SYNTHETIC_GITHUB_APP")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start isolated synthetic key writer");
    let bundle = json!({"kind":"github_app", "client_id":CLIENT_ID, "web_base":origin,
        "obtained_at":1, "token":{"access_token":"synthetic-github-expired", "refresh_token":REFRESH, "expires_in":120}});
    child
        .stdin
        .take()
        .expect("fixture credential input")
        .write_all(bundle.to_string().as_bytes())
        .expect("write synthetic bundle");
    let output = child.wait_with_output().expect("complete scoped key write");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn serve_github(listener: TcpListener, config: ProviderConfigRegistry) {
    serve_refresh(&listener, || {}, RENEWED);
    let issue = json!({"number":42,"title":TITLE,"state":"open",
                      "html_url":"https://github.example.invalid/synthetic/project/issues/42",
                      "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
                      "labels":[],"assignees":[]})
    .to_string();
    let bearer = format!("Bearer {RENEWED}");
    let auth = ("authorization", bearer.as_str());
    const ISSUE: &str = "/api/v3/repos/synthetic/project/issues/42";
    for _ in 0..2 {
        serve_read(&listener, ISSUE, &issue, auth);
        serve_read(&listener, &format!("{ISSUE}/comments"), "[]", auth);
    }
    serve_refresh(&listener, || {}, CREATE_TOKEN);
    let (mut stream, _) = listener.accept().expect("receive the GitHub create");
    let bearer = format!("Bearer {CREATE_TOKEN}");
    let request = read_synthetic_request(&stream, ("authorization", bearer.as_str())).unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/api/v3/repos/synthetic/project/issues");
    let draft: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(draft["title"], TITLE);
    assert_eq!(draft["body"], CREATE_BODY);
    assert_eq!(
        draft["labels"],
        json!(["category:task", "fixture", "priority:high"])
    );
    respond_with_status(
        &mut stream,
        "201 Created",
        &json!({"number":43,"title":TITLE,"body":CREATE_BODY,"state":"open",
                "html_url":"https://github.example.invalid/synthetic/project/issues/43",
                "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
                "labels":[{"name":"category:task"},{"name":"priority:high"},{"name":"fixture"}],
                "assignees":[]})
        .to_string(),
    );
    serve_refresh(
        &listener,
        || {
            config
                .update(|connections| {
                    connections[0].disabled = true;
                    Ok(())
                })
                .expect("change the source during refresh");
        },
        "synthetic-github-must-not-launch",
    );
}

fn serve_refresh(listener: &TcpListener, before_reply: impl FnOnce(), new_token: &str) {
    let (mut stream, _) = listener
        .accept()
        .expect("receive synthetic refresh request");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("bound refresh read");
    let mut request = BufReader::new(&stream);
    let mut line = String::new();
    request
        .read_line(&mut line)
        .expect("read refresh request target");
    assert!(line.starts_with("POST /login/oauth/access_token "));
    let mut length = None;
    loop {
        line.clear();
        let bytes = request.read_line(&mut line).expect("read refresh header");
        if bytes == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((_, value)) = line
            .split_once(':')
            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let length = length
        .filter(|&bytes| bytes <= 4096)
        .expect("bounded refresh JSON length");
    let mut body = vec![0; length];
    request.read_exact(&mut body).expect("read refresh JSON");
    let body: Value = serde_json::from_slice(&body).expect("synthetic refresh body");
    assert!(
        body["client_id"] == CLIENT_ID
            && body["grant_type"] == "refresh_token"
            && body["refresh_token"] == REFRESH,
        "only the host uses its expected synthetic refresh credential"
    );
    before_reply();
    respond(
        &mut stream,
        &json!({"access_token": new_token, "expires_in": 3600}).to_string(),
    );
}
