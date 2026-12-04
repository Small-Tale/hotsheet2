//! HS2-5P32MR: an installed CLI supplies existing credentials only to exact approved package bytes.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{stage_bin, workspace_bin};

const TOKEN: &str = "synthetic-cli-token";

#[test]
fn hs2_5p32mr_installed_cli_reads_through_exactly_approved_provider_bytes() {
    let temp = tempfile::tempdir().expect("isolated CLI package and store");
    let root = temp.path();
    let bundled = root.join("prefix/share/hotsheet2/ticket-sources/gitlab");
    let bin = root.join("prefix/bin");
    fs::create_dir_all(&bin).expect("create native root");
    let real_cli = workspace_bin::path("hotsheet-cli");
    let cli = bin.join(real_cli.file_name().expect("native binary name"));
    stage_bin::stage(&real_cli, &cli).expect("install native binary");

    let foreign = root.join("separate-source");
    let real_provider = workspace_bin::path("hs-ticket-source-gitlab");
    let program = real_provider.file_name().expect("native executable name");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hotsheet-extsync/bundled/gitlab/manifest.toml");
    for dir in [&bundled, &foreign] {
        fs::create_dir_all(dir.join("bin")).expect("create package directory");
        stage_bin::stage(&real_provider, &dir.join("bin").join(program))
            .expect("stage provider executable");
        fs::copy(&manifest, dir.join("manifest.toml")).expect("stage manifest");
    }
    fs::write(foreign.join("README.md"), "separately installed package").expect("change digest");

    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary ticket store");
    let home = root.join("home");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind synthetic provider");
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id": "legacy-gitlab",
        "provider": "gitlab",
        "locator": "synthetic/project",
        "settings": {
            "api_base": format!("http://{}", listener.local_addr().expect("fixture address")),
            "credential": {"secret": "synthetic-cli-key"}
        }
    }))
    .expect("existing external provider connection");
    ProviderConfigRegistry::for_store_in(&home, store.root())
        .expect("provider registry")
        .save(&[connection])
        .expect("save existing registry");
    let fixture = std::thread::spawn(move || serve_gitlab_reads(listener));

    let read = || {
        let body = run(
            &cli,
            &home,
            &[
                "-C",
                store.root().to_str().unwrap(),
                "provider-get",
                "legacy-gitlab",
                "42",
            ],
        );
        let ticket: Value = serde_json::from_slice(&body).expect("JSON ticket output");
        assert_eq!(ticket["qualified_id"], "legacy-gitlab:42");
        assert_eq!(ticket["title"], "Synthetic packaged CLI issue");
    };
    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    read();
    assert!(!data.exists(), "an unenrolled package uses native fallback");

    run(
        &cli,
        &home,
        &["plugin", "install", foreign.to_str().unwrap(), "--yes"],
    );
    read();
    assert!(
        !data.exists(),
        "same id and different approved bytes use native fallback"
    );

    run(
        &cli,
        &home,
        &["plugin", "install", bundled.to_str().unwrap(), "--yes"],
    );
    read();
    assert!(
        data.is_dir(),
        "approved bundled provider created its runtime data directory"
    );

    fs::remove_dir_all(&data).expect("reset proof marker in isolated home");
    fs::remove_file(bundled.join("bin").join(program)).expect("remove package executable");
    read();
    assert!(
        !data.exists(),
        "a missing bundled executable uses native fallback"
    );
    fixture.join().expect("synthetic GitLab exchanges");
}

fn run(cli: &Path, home: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new(cli)
        .args(args)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_API_KEY_SYNTHETIC_CLI_KEY", TOKEN)
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .output()
        .expect("run isolated CLI");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn serve_gitlab_reads(listener: TcpListener) {
    let issue = json!({"iid":42,"title":"Synthetic packaged CLI issue","state":"opened",
                      "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
                      "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z",
                      "labels":[],"assignees":[]})
    .to_string();
    let target = "/projects/synthetic%2Fproject/issues/42";
    let notes = format!("{target}/notes");
    for _ in 0..4 {
        for (path, body) in [(target, issue.as_str()), (notes.as_str(), "[]")] {
            let (mut stream, _) = listener.accept().expect("receive native provider request");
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
                Some(path)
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
                "native request uses the resolved synthetic credential"
            );
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("send provider response");
        }
    }
}
