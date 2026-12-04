//! Account-free upgrade exercises the real subprocess and HTTP client for each provider.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_extsync::{descriptor, open_runtime_provider};
use hotsheet_plugin_host::PluginStatus;
use hotsheet_plugin_protocol::Transport;
use hotsheet_ticketing::{ProviderConfigRegistry, ProviderError, TicketProvider};
use serde_json::{Value, json};

use super::start_trusted;

const TOKEN: &str = "synthetic-wire-token";
const EMAIL: &str = "synthetic@example.invalid";
const CREATED: &str = "2026-01-01T00:00:00Z";
const UPDATED: &str = "2026-01-01T00:01:00Z";

#[test]
fn hs2_5p32mr_legacy_connections_read_through_both_plugin_transports() {
    for transport in [Transport::Json, Transport::Protobuf] {
        let temp = tempfile::tempdir().expect("isolated connection registry and plugin home");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind synthetic provider HTTP");
        let base = format!("http://{}", listener.local_addr().expect("fixture URL"));
        let legacy = json!({"connections": [
            {"id":"legacy-github", "provider":"github", "locator":"synthetic/project", "default":true,
             "settings":{"api_base":base,"attachment_repo":"synthetic/assets",
                         "credential":{"secret":"host-github"}}},
            {"id":"legacy-gitlab", "provider":"gitlab", "locator":"synthetic/project",
             "settings":{"api_base":base,"credential":{"secret":"host-gitlab"}}},
            {"id":"legacy-jira", "provider":"jira", "locator":"SYNTH",
             "settings":{"base_url":base,"email":EMAIL,"credential":{"secret":"host-jira"}}},
        ]});
        let persisted = legacy.to_string();
        let config = temp.path().join("provider-connections.json");
        std::fs::write(&config, &persisted).expect("previously saved connection registry");
        let registry = ProviderConfigRegistry::new(&config);
        let server = std::thread::spawn(move || serve_reads(listener));

        for connection in registry.load().expect("load old connection records") {
            let host = start_trusted(temp.path(), &connection.provider, transport);
            let mut disabled = connection.clone();
            disabled.disabled = true;
            assert!(matches!(
                open_runtime_provider(host.clone(), &disabled, TOKEN.into()),
                Err(ProviderError::Disabled { connection_id }) if connection_id == connection.id
            ));
            assert_eq!(
                host.status(&connection.provider),
                Some(PluginStatus::Stopped)
            );

            let provider = open_runtime_provider(host.clone(), &connection, TOKEN.into())
                .expect("open old connection through its first-party plugin");
            let before = descriptor(&connection).expect("old descriptor");
            let after = provider.descriptor();
            assert_eq!(after.connection_id, before.connection_id);
            assert_eq!(after.locator, before.locator);
            assert_eq!(after.display_name, before.display_name);
            assert_eq!(after.default, before.default);
            assert_eq!(
                after.capabilities.attachments,
                before.capabilities.attachments
            );
            let id = if connection.provider == "jira" {
                "SYNTH-42"
            } else {
                "42"
            };
            let ticket = provider.get(id).expect("read through real provider HTTP");
            assert_eq!(ticket.connection_id, connection.id);
            assert_eq!(ticket.native_id, id);
            assert_eq!(ticket.qualified_id, format!("{}:{id}", connection.id));
            assert_eq!(ticket.title, "Pre-existing synthetic issue");
            assert_eq!(ticket.concurrency_token.as_deref(), Some(UPDATED));
            assert!(
                matches!(host.status(&connection.provider), Some(PluginStatus::Running { transport: actual, .. }) if actual == transport)
            );
            host.shutdown_all();
        }
        server.join().expect("synthetic HTTP exchange");
        assert_eq!(
            std::fs::read_to_string(config).expect("unchanged registry"),
            persisted
        );
    }
}

fn serve_reads(listener: TcpListener) {
    let auth = [
        ("authorization", format!("Bearer {TOKEN}")),
        ("private-token", TOKEN.into()),
        (
            "authorization",
            format!("Basic {}", STANDARD.encode(format!("{EMAIL}:{TOKEN}"))),
        ),
    ];
    let github = json!({"number":42,"title":"Pre-existing synthetic issue","state":"open",
                       "html_url":"https://github.example.invalid/synthetic/project/issues/42",
                       "created_at":CREATED,"updated_at":UPDATED,"labels":[],"assignees":[]});
    let gitlab = json!({"iid":42,"title":"Pre-existing synthetic issue","state":"opened",
                       "web_url":"https://gitlab.example.invalid/synthetic/project/-/issues/42",
                       "created_at":CREATED,"updated_at":UPDATED,"labels":[],"assignees":[]});
    let jira = json!({"key":"SYNTH-42", "fields":{
        "summary":"Pre-existing synthetic issue","status":{"statusCategory":{"key":"new"}},
        "issuetype":{"name":"Task"},"labels":[],"created":CREATED,"updated":UPDATED
    }});
    for (path, auth_index, response) in [
        ("/repos/synthetic/project/issues/42", 0, github),
        ("/repos/synthetic/project/issues/42/comments", 0, json!([])),
        ("/projects/synthetic%2Fproject/issues/42", 1, gitlab),
        (
            "/projects/synthetic%2Fproject/issues/42/notes",
            1,
            json!([]),
        ),
        ("/rest/api/3/issue/SYNTH-42", 2, jira),
        (
            "/rest/api/3/issue/SYNTH-42/comment",
            2,
            json!({"total":0,"comments":[]}),
        ),
    ] {
        serve_response(&listener, path, &auth[auth_index], response);
    }
}

fn serve_response(listener: &TcpListener, path: &str, auth: &(&str, String), response: Value) {
    let (mut stream, _) = listener.accept().expect("receive native provider request");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("bound request read");
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .expect("bound response write");
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read request line");
    let mut parts = line.split_whitespace();
    assert_eq!(parts.next(), Some("GET"));
    assert_eq!(
        parts.next().and_then(|target| target.split('?').next()),
        Some(path)
    );
    let mut authenticated = false;
    loop {
        line.clear();
        let bytes = reader.read_line(&mut line).expect("read request header");
        if bytes == 0 || line.trim().is_empty() {
            break;
        }
        authenticated |= line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case(auth.0) && value.trim() == auth.1
        });
    }
    assert!(
        authenticated,
        "native request used its resolved synthetic credential"
    );
    let body = response.to_string();
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("send fixture response");
}
