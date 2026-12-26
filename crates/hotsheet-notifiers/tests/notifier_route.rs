//! HS2-4JVJEV: route activation for the built-in notifiers. A registry built with the
//! packaged `notifiers` route delivers through `hs-notifier` only while the package's
//! exact bytes match a machine approval; before approval, after the package changes and
//! once its executable is gone, the same notifier delivers in process. Either way the
//! provider receives the same request, the dispatcher records the same outcome and the
//! descriptors stay the built-ins' own (source `built_in`). Runs over JSON-RPC and
//! protobuf; synthetic data only.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use hotsheet_notify::message::{EventKind, Message};
use hotsheet_notify::notifier_plugin::NotifierRoute;
use hotsheet_notify::render::render;
use hotsheet_notify::settings::Resolved;
use hotsheet_notify::{ChannelConfig, Dispatcher, NotificationConfig, Outcome, Registry};
use hotsheet_plugin_host::{HostConfig, PLUGIN_DATA_DIR, PluginStatus};
use hotsheet_plugin_protocol::Transport as Wire;
use serde_json::json;

const PACKAGE: &str = "notifiers";
const WIRES: [Wire; 2] = [Wire::Json, Wire::Protobuf];

struct Install {
    _root: tempfile::TempDir,
    home: PathBuf,
    /// The packaged tree: `share/hotsheet2/notifiers`.
    tree: PathBuf,
    package: PathBuf,
    program: PathBuf,
}

/// A packaged `notifiers` tree holding the bundled manifest and the real `hs-notifier`.
fn install() -> Install {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = hotsheet_sync::paths::canonicalize(temp.path()).expect("canonical root");
    let home = root.join("home");
    let tree = root.join("prefix/share/hotsheet2/notifiers");
    let package = tree.join(PACKAGE);
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(package.join("bin")).expect("package bin");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled/notifiers/manifest.toml"),
        package.join("manifest.toml"),
    )
    .expect("stage manifest");
    // HS2-4TCTEW: the stable snapshot, copied so the package holds its own bytes.
    let exe = workspace_bin::path("hs-notifier");
    let program = package.join("bin").join(exe.file_name().expect("exe name"));
    std::fs::copy(&exe, &program).expect("stage hs-notifier");
    Install {
        _root: temp,
        home,
        tree,
        package,
        program,
    }
}

fn route(install: &Install, wire: Wire) -> NotifierRoute {
    let mut config = HostConfig::new(install.home.clone(), "hotsheet-test", "0.0.0");
    config.transports = vec![wire];
    config.default_deadline = Duration::from_secs(20);
    config.shutdown_grace = Duration::from_secs(2);
    NotifierRoute::owned(config, &install.tree).expect("packaged notifiers")
}

fn ran_plugin(install: &Install) -> bool {
    install.home.join(PLUGIN_DATA_DIR).join(PACKAGE).exists()
}

fn reset_proof(install: &Install) {
    let data = install.home.join(PLUGIN_DATA_DIR).join(PACKAGE);
    if data.exists() {
        std::fs::remove_dir_all(data).expect("reset the proof marker");
    }
}

/// A loopback server that answers one request per entry of `replies`, in order, and hands
/// back each raw request it read (head and body).
fn serve_replies(replies: &[&'static str]) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let replies = replies.to_vec();
    let server = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for reply in replies {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut head = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("read line");
                head.push_str(&line);
                if line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            let length = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().expect("length"))
                })
                .unwrap_or(0);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).expect("body");
            stream.write_all(reply.as_bytes()).expect("reply");
            seen.push(head + &String::from_utf8_lossy(&body));
        }
        seen
    });
    (url, server)
}

const OK_EMPTY: &str = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
const OK_ID: &str =
    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 11\r\n\r\n{\"id\":\"n1\"}";
const UNAVAILABLE: &str =
    "HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 4\r\n\r\nbusy";

/// The request without the parts that differ between runs: `Host` (the port) and the
/// webhook's timestamp and signature.
fn normalized(request: &str) -> String {
    request
        .split("\r\n")
        .filter(|line| {
            let line = line.to_ascii_lowercase();
            !line.starts_with("host:")
                && !line.starts_with("x-hotsheet-timestamp:")
                && !line.starts_with("x-hotsheet-signature:")
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn message() -> Message {
    let mut message = Message::new(EventKind::Test, "HS2-AAAAAA synthetic");
    message.body = "Synthetic **body**.".into();
    message
}

/// One webhook delivery through `registry`; the outcome and the request the provider saw.
fn deliver_webhook(registry: &Registry) -> (Result<Option<String>, String>, String) {
    let (url, server) = serve_replies(&[OK_EMPTY]);
    let notifier = registry.get("webhook").expect("webhook");
    let rendered = render(&message(), &notifier.descriptor().capabilities);
    let settings = Resolved(
        serde_json::from_value(json!({
            "url": format!("{url}/hook"),
            "signing_secret": "synthetic-signing-secret",
        }))
        .expect("settings"),
    );
    let outcome = notifier
        .deliver("team", &rendered, &settings)
        .map_err(|error| error.message);
    let mut requests = server.join().expect("server");
    (outcome, normalized(&requests.remove(0)))
}

#[test]
fn hs2_4jvjev_builtins_route_through_the_package_only_while_approved() {
    hotsheet_notifiers::install();
    let native = deliver_webhook(&Registry::live_routed(Path::new("/nonexistent"), None));
    assert_eq!(native.0, Ok(None));
    for wire in WIRES {
        let install = install();
        let route = route(&install, wire);
        let registry = Registry::live_routed(&install.home, Some(&route));
        // Listings and approvals see the built-ins, whatever delivers them.
        assert_eq!(
            registry.descriptors(),
            Registry::builtin_only().descriptors(),
            "{wire:?}"
        );
        assert!(
            registry
                .get("webhook")
                .is_some_and(|n| n.content_digest().is_none())
        );

        // Discovered but not approved: native delivery, and the plugin never starts.
        assert_eq!(deliver_webhook(&registry), native, "{wire:?}");
        assert!(!ran_plugin(&install), "unapproved package is unused");

        // Approved: the same request, now sent by hs-notifier.
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &install.package)
            .expect("approve");
        assert_eq!(deliver_webhook(&registry), native, "{wire:?}");
        assert!(ran_plugin(&install), "the approved package delivered");
        assert!(matches!(
            route.host().status(PACKAGE),
            Some(PluginStatus::Running { .. })
        ));

        // Changed bytes no longer match the approval: back to native delivery.
        route.host().shutdown_all();
        reset_proof(&install);
        let manifest = install.package.join("manifest.toml");
        let mut text = std::fs::read_to_string(&manifest).expect("manifest");
        text.push_str("# synthetic change\n");
        std::fs::write(&manifest, text).expect("change manifest");
        assert_eq!(deliver_webhook(&registry), native, "{wire:?}");
        assert!(!ran_plugin(&install), "a changed package is refused");

        // A package without its executable is not runnable either.
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &install.package)
            .expect("approve the change");
        std::fs::remove_file(&install.program).expect("remove hs-notifier");
        assert_eq!(deliver_webhook(&registry), native, "{wire:?}");
        assert!(!ran_plugin(&install), "nothing started the plugin");
    }
}

/// The dispatcher's flow through the routed registry: settings resolution from the key
/// registry, a retried 503 and the recorded delivery, as in process.
#[test]
fn hs2_4jvjev_dispatcher_retries_and_records_through_the_approved_package() {
    hotsheet_notifiers::install();
    let dispatch = |registry: Registry| {
        let (url, server) = serve_replies(&[UNAVAILABLE, OK_ID]);
        let mut secrets = BTreeMap::new();
        secrets.insert("ntfy-token".to_string(), "synthetic-token".to_string());
        let dispatcher = Dispatcher::new(Arc::new(registry), Arc::new(secrets), None).with_retry(
            hotsheet_notify::dispatch::RetryPolicy {
                backoff: vec![Duration::from_millis(1)],
            },
            Arc::new(|_| {}),
        );
        let config = NotificationConfig {
            channels: vec![ChannelConfig {
                id: "phone".into(),
                notifier: "ntfy".into(),
                label: None,
                enabled: true,
                settings: serde_json::from_value(json!({
                    "server": url,
                    "topic": "synthetic-topic",
                    "token": {"secret": "ntfy-token"},
                }))
                .expect("settings"),
                plugin_digest: None,
                quiet_hours: None,
                max_per_hour: None,
            }],
            ..NotificationConfig::default()
        };
        let record = dispatcher
            .deliver_to(&config, "phone", &message())
            .expect("known channel");
        let requests: Vec<String> = server
            .join()
            .expect("server")
            .iter()
            .map(|r| normalized(r))
            .collect();
        (
            record.outcome,
            record.attempts,
            record.provider_id,
            record.error,
            requests,
        )
    };
    let native = dispatch(Registry::live_routed(Path::new("/nonexistent"), None));
    assert_eq!(native.0, Outcome::Delivered);
    assert_eq!(native.1, 2);
    assert_eq!(native.2.as_deref(), Some("n1"));
    for wire in WIRES {
        let install = install();
        let route = route(&install, wire);
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &install.package)
            .expect("approve");
        let routed = dispatch(Registry::live_routed(&install.home, Some(&route)));
        assert_eq!(routed, native, "{wire:?}");
        assert!(ran_plugin(&install), "{wire:?}: the package delivered");
    }
}
