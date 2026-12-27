//! HS2-5P32MR: standalone provider details select exact approved package bytes.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

#[path = "installed_ticket_source/assign.rs"]
mod assign;
#[path = "installed_ticket_source/assign_current.rs"]
mod assign_current;
#[path = "installed_ticket_source/attached_example.rs"]
mod attached_example;
#[path = "installed_ticket_source/attachment_transfer.rs"]
mod attachment_transfer;
#[path = "installed_ticket_source/backlinks.rs"]
mod backlinks;
#[path = "support/change_feed.rs"]
mod change_feed;
#[path = "installed_ticket_source/close.rs"]
mod close;
#[path = "installed_ticket_source/collection.rs"]
mod collection;
#[path = "installed_ticket_source/detail_alias.rs"]
mod detail_alias;
#[path = "installed_ticket_source/github_app.rs"]
mod github_app;
#[path = "installed_ticket_source/github_webhook.rs"]
mod github_webhook;
#[path = "installed_ticket_source/gitlab_create.rs"]
mod gitlab_create;
#[path = "installed_ticket_source/hosted_create.rs"]
mod hosted_create;
#[path = "installed_ticket_source/hosted_detail.rs"]
mod hosted_detail;
#[path = "installed_ticket_source/hosted_operation.rs"]
mod hosted_operation;
#[path = "installed_ticket_source/hosted_page.rs"]
mod hosted_page;
#[path = "installed_ticket_source/hosted_update.rs"]
mod hosted_update;
#[path = "installed_ticket_source/jira_create.rs"]
mod jira_create;
#[path = "installed_ticket_source/jira_outbox_headless.rs"]
mod jira_outbox_headless;
#[path = "installed_ticket_source/jira_overlay.rs"]
mod jira_overlay;
#[path = "installed_ticket_source/note_append.rs"]
mod note_append;
#[path = "installed_ticket_source/plugin_lifecycle.rs"]
mod plugin_lifecycle;
#[path = "installed_ticket_source/purge.rs"]
mod purge;
#[path = "installed_ticket_source/restore.rs"]
mod restore;
#[path = "installed_ticket_source/shared_supervision.rs"]
mod shared_supervision;
#[path = "../../test-support/signed_github_webhook.rs"]
mod signed_github_webhook;
#[path = "../../test-support/stage_bin.rs"]
mod stage_bin;
#[path = "installed_ticket_source/timed_update.rs"]
mod timed_update;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

const SECRET: &str = "synthetic-installed-server-secret";
const TOKEN: &str = "synthetic-installed-provider-token";
const JIRA_EMAIL: &str = "synthetic@example.invalid";
const TITLE: &str = "Synthetic installed server issue";

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn hs2_5p32mr_installed_server_reads_gitlab_details_through_exactly_approved_bytes() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let (server, resources) = stage_server(root);
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let config =
        ProviderConfigRegistry::for_store_in(&home, store.root()).expect("fixture registry");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind synthetic GitLab provider");
    let base = format!(
        "http://{}",
        listener.local_addr().expect("GitLab fixture address")
    );
    let mut connection: ProviderConnection = serde_json::from_value(json!({
        "id": "legacy-gitlab",
        "provider": "gitlab",
        "locator": "synthetic/project",
        "settings": {"api_base": base, "credential": {"secret": "synthetic-server-key"}}
    }))
    .expect("existing connection");
    config
        .save(std::slice::from_ref(&connection))
        .expect("seed explicit fixture home");
    let fixture_http = std::thread::spawn(move || serve_gitlab_reads(listener));

    let (_server, url) = start_server(&server, store.root(), &home, root);
    let get = || check_detail(&url, "legacy-gitlab", "42");
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    get();
    assert!(
        !data.exists(),
        "unapproved package detail uses the native provider"
    );
    TrustStore::new(&home)
        .approve("gitlab", &resources.join("gitlab"))
        .expect("exact approval in the isolated machine home");
    get();
    assert!(
        data.is_dir(),
        "approved packaged detail starts the real subprocess"
    );

    // Same server and qualified connection ID, with an endpoint change between reads.
    // A process retained across the reads would reject the replaced Configure context.
    connection.settings["api_base"] = format!("{base}/next").into();
    config.save(&[connection]).expect("change fixture endpoint");
    get();
    fixture_http
        .join()
        .expect("synthetic native HTTP exchanges");
}

#[test]
fn hs2_5p32mr_installed_server_reads_jira_details_after_exact_approval_and_restart() {
    let fixture = tempfile::tempdir().expect("isolated Jira package, store and home");
    let root = fixture.path();
    let (server, resources) = stage_server(root);
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let config =
        ProviderConfigRegistry::for_store_in(&home, store.root()).expect("fixture registry");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind synthetic Jira provider");
    let base = format!(
        "http://{}",
        listener.local_addr().expect("Jira fixture address")
    );
    let mut connection: ProviderConnection = serde_json::from_value(json!({
        "id": "legacy-jira",
        "provider": "jira",
        "locator": "SYNTH",
        "settings": {"base_url": base, "email": JIRA_EMAIL, "credential": {"secret": "synthetic-server-key"}}
    })).expect("existing Jira connection");
    config
        .save(std::slice::from_ref(&connection))
        .expect("seed explicit fixture home");
    let fixture_http = std::thread::spawn(move || serve_jira_reads(listener));

    let (running, url) = start_server(&server, store.root(), &home, root);
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("jira");
    check_detail(&url, "legacy-jira", "SYNTH-42");
    assert!(
        !data.exists(),
        "unapproved Jira package detail uses the native provider"
    );
    let package = resources.join("jira");
    let extra = package.join("synthetic-previous-package.txt");
    fs::write(&extra, "different package digest").expect("prepare a different synthetic digest");
    let trust = TrustStore::new(&home);
    trust
        .approve("jira", &package)
        .expect("record a different package approval");
    fs::remove_file(extra).expect("restore exact fixture package");
    check_detail(&url, "legacy-jira", "SYNTH-42");
    assert!(
        !data.exists(),
        "a different approved digest uses the native provider"
    );

    trust
        .approve("jira", &package)
        .expect("exact approval in the isolated machine home");
    check_detail(&url, "legacy-jira", "SYNTH-42");
    assert!(
        data.is_dir(),
        "approved Jira detail starts the packaged subprocess"
    );

    // HS2-FBJNBD: stop the server the way its owner does, by closing stdin, so it ends
    // the packaged provider and waits for it to exit. A hard kill only closes the
    // provider's job, which Windows finishes asynchronously; meanwhile the provider still
    // holds `data` as its working directory, and removing it fails with os error 32.
    let provider = plugin_pid(&test_agent(Duration::from_secs(30)), &url, "jira");
    let mut running = running;
    drop(running.0.stdin.take());
    assert!(
        running.0.wait().expect("reap the stopped server").success(),
        "the server stops cleanly when its owner closes stdin"
    );
    assert!(
        !hotsheet_process_journal::process_liveness::pid_alive(
            u32::try_from(provider).expect("provider pid")
        ),
        "server shutdown ended the packaged provider"
    );
    drop(running);
    fs::remove_dir_all(&data).expect("clear the isolated subprocess marker");
    connection.settings["base_url"] = format!("{base}/next").into();
    config
        .save(&[connection])
        .expect("update saved Jira endpoint");
    let (_restarted, url) = start_server(&server, store.root(), &home, root);
    check_detail(&url, "legacy-jira", "SYNTH-42");
    assert!(
        data.is_dir(),
        "restarted server selects the approved package again"
    );
    fixture_http.join().expect("synthetic Jira HTTP exchanges");
}

fn plugin_pid(agent: &ureq::Agent, url: &str, id: &str) -> u64 {
    let status = plugin_status(agent, url, id);
    status["pid"]
        .as_u64()
        .unwrap_or_else(|| panic!("{id} is not running: {status}"))
}

/// The management supervisor status of package `id` (`state`, and `pid` while running).
fn plugin_status(agent: &ureq::Agent, url: &str, id: &str) -> Value {
    let reply = agent
        .get(&format!("{url}/plugins"))
        .header("x-hotsheet-secret", SECRET)
        .call()
        .unwrap();
    let data: Value = serde_json::from_reader(reply.into_body().into_reader()).unwrap();
    data["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plugin| plugin["id"] == id)
        .unwrap_or_else(|| panic!("{id} is listed: {data}"))["status"]
        .clone()
}

/// HS2-PECPT1: a provider that did not start since `before` is stopped or keeps its process.
/// This replaces deleting the data directory, which Windows refuses while it is a live
/// provider's working directory.
fn assert_no_new_launch(before: &Value, after: &Value, context: &str) {
    assert!(
        after["state"] != "running" || after == before,
        "{context}: {before} then {after}"
    );
}

fn stage_server(root: &Path) -> (PathBuf, PathBuf) {
    let prefix = root.join("prefix");
    let bin = prefix.join("bin");
    fs::create_dir_all(&bin).expect("create package bin");
    let built = workspace_bin::path("hotsheet-server");
    let server = bin.join(built.file_name().expect("server binary name"));
    stage_bin::stage(&built, &server).expect("stage server binary");
    let resources = prefix.join("share/hotsheet2/ticket-sources");
    for id in ["github", "gitlab", "jira"] {
        let provider = workspace_bin::path(&format!("hs-ticket-source-{id}"));
        let dest = resources.join(id);
        fs::create_dir_all(dest.join("bin")).expect("create provider bin");
        stage_bin::stage(
            &provider,
            &dest.join("bin").join(provider.file_name().unwrap()),
        )
        .expect("stage provider executable");
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../hotsheet-extsync/bundled/{id}/manifest.toml"));
        fs::copy(manifest, dest.join("manifest.toml")).expect("stage provider manifest");
    }
    (server, resources)
}

/// A server answer as ureq 3 returns it.
type Reply = ureq::http::Response<ureq::Body>;

/// The workspace HTTP baseline with an overall bound; 4xx and 5xx answers are errors.
fn test_agent(timeout: Duration) -> ureq::Agent {
    hotsheet_http::build(hotsheet_http::config().timeout_global(Some(timeout)))
}

/// ureq 3 drops the body of an answer it reports as `StatusCode`, so a request whose
/// refusal the test inspects reads 4xx and 5xx answers as responses instead.
trait AnswerStatus {
    fn answer_status(self) -> Self;
}

impl<B> AnswerStatus for ureq::RequestBuilder<B> {
    fn answer_status(self) -> Self {
        self.config().http_status_as_error(false).build()
    }
}

/// HS2-WFNQKA: run a change-feed read whose `get` answers synchronously (these tests use a
/// blocking HTTP agent), so the future completes on its first poll.
fn feed<T>(read: impl std::future::Future<Output = T>) -> T {
    let mut read = std::pin::pin!(read);
    match read
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(value) => value,
        std::task::Poll::Pending => panic!("a synchronous change-feed read never waits"),
    }
}

fn json_body(response: Reply) -> Value {
    serde_json::from_reader(response.into_body().into_reader()).expect("JSON response body")
}

/// The JSON body of a request sent with [`AnswerStatus`] that must answer `status`.
fn refused(result: Result<Reply, ureq::Error>, status: u16, context: &str) -> Value {
    let response = result.unwrap_or_else(|error| panic!("{context}: {error}"));
    assert_eq!(response.status(), status, "{context}");
    json_body(response)
}

/// A typed provider rate-limit refusal sent with [`AnswerStatus`]: asserts HTTP 429 and returns the
/// JSON body with its `Retry-After` value (HS2-P6VGDC).
fn rate_limited(result: Result<Reply, ureq::Error>, context: &str) -> (Value, Option<String>) {
    let response = result.unwrap_or_else(|error| panic!("{context}: {error}"));
    assert_eq!(response.status(), 429, "{context}");
    let retry_after = hotsheet_http::header(&response, "Retry-After").map(str::to_owned);
    (json_body(response), retry_after)
}

fn check_detail(url: &str, connection: &str, native_id: &str) {
    let agent = test_agent(Duration::from_secs(30));
    let response = agent
        .get(&format!("{url}/providers/{connection}/tickets/{native_id}"))
        .header("x-hotsheet-secret", SECRET)
        .call()
        .expect("authenticated provider detail");
    let ticket: Value =
        serde_json::from_reader(response.into_body().into_reader()).expect("ticket JSON");
    assert_eq!(ticket["qualified_id"], format!("{connection}:{native_id}"));
    assert_eq!(ticket["title"], TITLE);
}

fn start_server(binary: &Path, store: &Path, home: &Path, root: &Path) -> (Server, String) {
    start_server_with_outbox(binary, store, home, root, false)
}

fn start_server_with_outbox(
    binary: &Path,
    store: &Path,
    home: &Path,
    root: &Path,
    jira_outbox: bool,
) -> (Server, String) {
    start_server_in_layout(binary, store, home, root, jira_outbox, None)
}

fn start_server_in_layout(
    binary: &Path,
    store: &Path,
    home: &Path,
    root: &Path,
    jira_outbox: bool,
    desktop: Option<&Path>,
) -> (Server, String) {
    let log = root.join("server.stderr");
    let mut command = Command::new(binary);
    if let Some(resources) = desktop {
        command.env("HOTSHEET_DESKTOP_TICKET_SOURCES", resources);
    } else {
        command.env_remove("HOTSHEET_DESKTOP_TICKET_SOURCES");
    }
    let mut server = Server(
        command
            .arg("-C")
            .arg(store)
            .args([
                "--bind",
                "127.0.0.1:0",
                "--secret",
                SECRET,
                "--no-terminal-broker",
                "--exit-on-stdin-eof",
            ])
            .env("HOTSHEET_HOME", home)
            .env("HOTSHEET_CACHE_DIR", root.join("cache"))
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env("HOTSHEET_API_KEY_SYNTHETIC_SERVER_KEY", TOKEN)
            .env(
                "HOTSHEET_API_KEY_SYNTHETIC_ROTATED_KEY",
                plugin_lifecycle::ROTATED_TOKEN,
            )
            .env_remove("HOTSHEET_API_KEY_SYNTHETIC_GITHUB_APP")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env(
                "HOTSHEET_JIRA_WRITE_BEHIND",
                if jira_outbox { "1" } else { "" },
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(&log).expect("create fixture log"))
            .spawn()
            .expect("start relocated server"),
    );
    let stdout = server.0.stdout.take().expect("startup event stream");
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(url) = line
                .split_once("listening on ")
                .and_then(|(_, rest)| rest.split_whitespace().next())
            {
                let _ = send.send(url.to_owned());
            }
        }
    });
    let url = receive
        .recv_timeout(Duration::from_secs(60))
        .unwrap_or_else(|error| {
            panic!(
                "server startup: {error}: {}",
                fs::read_to_string(log).unwrap_or_default()
            );
        });
    (server, url)
}

fn serve_gitlab_detail(listener: &TcpListener, base: &str, requested: &str) {
    let issue = json!({"iid":42,"title":TITLE,"state":"opened",
                       "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
                       "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
                       "labels":[],"assignees":[]})
    .to_string();
    let issue_path = format!("{base}{GITLAB_COLLECTION}/{requested}");
    serve_read(listener, &issue_path, &issue, GITLAB_AUTH);
    serve_read(listener, &format!("{issue_path}/notes"), "[]", GITLAB_AUTH);
}

fn serve_gitlab_reads(listener: TcpListener) {
    for base in ["", "", "/next"] {
        serve_gitlab_detail(&listener, base, "42");
    }
}

fn serve_jira_reads(listener: TcpListener) {
    let issue = json!({"key":"SYNTH-42", "fields":{
        "summary":TITLE,"status":{"statusCategory":{"key":"new"}},
        "issuetype":{"name":"Task"},"labels":[],
        "created":"2026-01-01T00:00:00Z","updated":"2026-01-01T00:01:00Z"
    }})
    .to_string();
    let credential = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
    let auth = ("authorization", credential.as_str());
    for base in ["", "", "", "/next"] {
        let issue_path = format!("{base}/rest/api/3/issue/SYNTH-42");
        serve_read(&listener, &issue_path, &issue, auth);
        serve_read(
            &listener,
            &format!("{issue_path}/comment"),
            r#"{"total":0,"comments":[]}"#,
            auth,
        );
    }
}

const GITLAB_COLLECTION: &str = "/projects/synthetic%2Fproject/issues";
const GITLAB_AUTH: (&str, &str) = ("private-token", TOKEN);

fn register_gitlab_checkout(
    home: &Path,
    root: &Path,
    config: &ProviderConfigRegistry,
    connection: &str,
) -> String {
    use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};

    let project = root.join("checkout");
    fs::create_dir(&project).unwrap();
    CheckoutRegistry::new(home.join("checkouts.json"))
        .register_registered_sources(
            config,
            &project,
            Some("gitlab-fixture"),
            None,
            vec![TicketSource {
                connection_id: connection.to_owned(),
                provider: "gitlab".into(),
                locator: "synthetic/project".into(),
            }],
            Some(connection.to_owned()),
        )
        .expect("register linked synthetic checkout before server startup")
        .id
}

// HS2-RZGGJ2: the startup Trash sweep can issue its collection GET before a ticket
// request. Acknowledge it on GitLab's own listener before testing mutations.
fn serve_startup_gitlab_trash_scan(listener: &TcpListener, ready: mpsc::Sender<()>) {
    serve_read(listener, GITLAB_COLLECTION, "[]", GITLAB_AUTH);
    ready.send(()).expect("acknowledge the startup Trash scan");
}

fn serve_read(listener: &TcpListener, path: &str, body: &str, auth: (&str, &str)) {
    serve_request(listener, "GET", path, body, auth);
}

fn serve_request(listener: &TcpListener, method: &str, path: &str, body: &str, auth: (&str, &str)) {
    let (mut stream, _) = listener.accept().expect("receive provider request");
    let request = read_synthetic_request(&stream, auth).expect("read provider request");
    assert_eq!(request.method, method);
    assert_eq!(request.path, path);
    respond(&mut stream, body);
}

struct SyntheticRequest {
    method: String,
    path: String,
    query: String,
    body: Vec<u8>,
}

fn read_synthetic_request(stream: &TcpStream, auth: (&str, &str)) -> Option<SyntheticRequest> {
    read_bounded_synthetic_request(stream, auth, 16_384)
}

fn read_bounded_synthetic_request(
    stream: &TcpStream,
    auth: (&str, &str),
    max_body: usize,
) -> Option<SyntheticRequest> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("bound request read");
    let mut request = BufReader::new(stream);
    let mut line = String::new();
    if request.read_line(&mut line).expect("read request target") == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().expect("synthetic HTTP method").to_owned();
    let target = parts.next().expect("synthetic HTTP target");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = path.to_owned();
    let query = query.to_owned();
    let mut authenticated = false;
    let mut content_length = 0;
    loop {
        line.clear();
        let bytes = request.read_line(&mut line).expect("read request header");
        if bytes == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            authenticated |= name.eq_ignore_ascii_case(auth.0) && value.trim() == auth.1;
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().expect("synthetic request length");
            }
        }
    }
    assert!(
        authenticated,
        "synthetic provider {method} {path} failed the expected {} header check",
        auth.0
    );
    assert!(content_length <= max_body, "bounded synthetic request body");
    let mut body = vec![0; content_length];
    request
        .read_exact(&mut body)
        .expect("consume synthetic request body");
    Some(SyntheticRequest {
        method,
        path,
        query,
        body,
    })
}

fn respond(stream: &mut TcpStream, body: &str) {
    respond_with_status(stream, "200 OK", body);
}

fn respond_with_status(stream: &mut TcpStream, status: &str, body: &str) {
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("send provider response");
}
