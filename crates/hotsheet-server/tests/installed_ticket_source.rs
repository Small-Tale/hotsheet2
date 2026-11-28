//! HS2-5P32MR: the standalone server's GitLab detail route selects exact approved package bytes.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

const SECRET: &str = "synthetic-installed-server-secret";
const TOKEN: &str = "synthetic-installed-provider-token";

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
    let prefix = root.join("prefix");
    let bin = prefix.join("bin");
    fs::create_dir_all(&bin).expect("create package bin");
    let built = workspace_bin::path("hotsheet-server");
    let server = bin.join(built.file_name().expect("server binary name"));
    fs::copy(&built, &server).expect("stage server binary");
    let resources = prefix.join("share/hotsheet2/ticket-sources");
    for id in ["github", "gitlab", "jira"] {
        let provider = workspace_bin::path(&format!("hs-ticket-source-{id}"));
        let dest = resources.join(id);
        fs::create_dir_all(dest.join("bin")).expect("create provider bin");
        fs::copy(
            &provider,
            dest.join("bin").join(provider.file_name().unwrap()),
        )
        .expect("stage provider executable");
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../hotsheet-extsync/bundled/{id}/manifest.toml"));
        fs::copy(manifest, dest.join("manifest.toml")).expect("stage provider manifest");
    }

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
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let get = || {
        let response = agent
            .get(&format!("{url}/providers/legacy-gitlab/tickets/42"))
            .set("x-hotsheet-secret", SECRET)
            .call()
            .expect("authenticated provider detail");
        let ticket: Value = serde_json::from_reader(response.into_reader()).expect("ticket JSON");
        assert_eq!(ticket["qualified_id"], "legacy-gitlab:42");
        assert_eq!(ticket["title"], "Synthetic installed server issue");
    };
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

fn start_server(binary: &Path, store: &Path, home: &Path, root: &Path) -> (Server, String) {
    let log = root.join("server.stderr");
    let mut server = Server(
        Command::new(binary)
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
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env_remove("HOTSHEET_DESKTOP_TICKET_SOURCES")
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

fn serve_gitlab_reads(listener: TcpListener) {
    let issue = json!({"iid":42,"title":"Synthetic installed server issue","state":"opened",
                       "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
                       "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
                       "labels":[],"assignees":[]})
    .to_string();
    for base in ["", "", "/next"] {
        let issue_path = format!("{base}/projects/synthetic%2Fproject/issues/42");
        for (path, body) in [
            (&issue_path, issue.as_str()),
            (&format!("{issue_path}/notes"), "[]"),
        ] {
            let (mut stream, _) = listener.accept().expect("receive provider request");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("bound request read");
            let mut request = BufReader::new(&stream);
            let mut line = String::new();
            request.read_line(&mut line).expect("read request target");
            let mut parts = line.split_whitespace();
            assert_eq!(parts.next(), Some("GET"));
            assert_eq!(
                parts.next().and_then(|url| url.split('?').next()),
                Some(path.as_str())
            );
            let mut authenticated = false;
            loop {
                line.clear();
                let bytes = request.read_line(&mut line).expect("read request header");
                if bytes == 0 || line.trim().is_empty() {
                    break;
                }
                authenticated |= line.split_once(':').is_some_and(|(name, value)| {
                    name.eq_ignore_ascii_case("private-token") && value.trim() == TOKEN
                });
            }
            assert!(
                authenticated,
                "provider request uses resolved synthetic credential"
            );
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("send provider response");
        }
    }
}
