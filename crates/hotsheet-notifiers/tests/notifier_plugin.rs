//! HS2-MSZSQ8: notifier conformance through the `notifier` plugin boundary. The first-party
//! `hs-notifier` executable runs under the real plugin supervisor. Each case runs over
//! JSON-RPC and protobuf and compares the plugin path with the in-process built-in: the
//! advertised descriptors, the exact HTTP request a provider receives, the returned
//! provider id, and the error text and retry decision of each failure. The dispatcher's
//! own retry flow then runs unchanged on a plugin notifier.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use hotsheet_notifiers::{ntfy, webhook};
use hotsheet_notify::capability::NotifierSource;
use hotsheet_notify::message::{Attachment, EventKind, Message, Severity, TicketFacts};
use hotsheet_notify::notifier::LiveRunner;
use hotsheet_notify::notifier_plugin::{PluginNotifier, describe};
use hotsheet_notify::render::render;
use hotsheet_notify::settings::Resolved;
use hotsheet_notify::{
    ChannelConfig, DeliveryError, Dispatcher, NotificationConfig, Notifier, Outcome, Registry,
};
use hotsheet_plugin_host::{HostConfig, PluginHost, PluginStatus};
use hotsheet_plugin_protocol::Transport as Wire;
use serde_json::{Value, json};

const PLUGIN: &str = "notifiers";
const WIRES: [Wire; 2] = [Wire::Json, Wire::Protobuf];

struct Fixture {
    _root: tempfile::TempDir,
    host: Arc<PluginHost>,
    dir: PathBuf,
}

/// An approved `hs-notifier` package under a supervisor that offers only `wire`.
fn fixture(wire: Wire) -> Fixture {
    let root = tempfile::tempdir().expect("temp dir");
    let home = root.path().join("home");
    let dir = root.path().join("plugins").join(PLUGIN);
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(dir.join("bin")).expect("plugin dir");
    // HS2-4TCTEW: the stable snapshot, never the uplifted target path.
    let exe = workspace_bin::path("hs-notifier");
    let target = dir.join("bin").join(exe.file_name().expect("exe name"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&exe, &target).expect("link plugin binary");
    #[cfg(not(unix))]
    std::fs::copy(&exe, &target).expect("copy plugin binary");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"{PLUGIN}\"\ndisplay_name = \"Notifiers\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"notifier\"]\n\n[executable]\nprogram = \"bin/{}\"\n",
            target.file_name().expect("name").to_string_lossy()
        ),
    )
    .expect("manifest");
    let mut config = HostConfig::new(home, "hotsheet-test", "0.0.0");
    config.transports = vec![wire];
    config.default_deadline = Duration::from_secs(20);
    config.shutdown_grace = Duration::from_secs(2);
    let host = PluginHost::new(config);
    host.register(&dir).expect("register");
    host.trust_store().approve(PLUGIN, &dir).expect("approve");
    Fixture {
        _root: root,
        host,
        dir,
    }
}

fn plugin_notifier(f: &Fixture, id: &str) -> PluginNotifier {
    describe(&f.host, PLUGIN, &NotifierSource::BuiltIn)
        .expect("describe")
        .into_iter()
        .find(|notifier| notifier.descriptor().id == id)
        .expect("served notifier")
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
const BAD_REQUEST: &str =
    "HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 7\r\n\r\nbad-req";

/// The request with the parts that differ between two runs removed: the server's port in
/// `Host` and the webhook's timestamp and signature (checked separately).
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

fn header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    request.split("\r\n").find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

fn rich_message() -> Message {
    let mut message = Message::new(EventKind::TicketStatusChanged, "HS2-AAAAAA shipped");
    message.body = "Moved to **Completed**.\n\n- one\n- two".into();
    message.severity = Severity::Warning;
    message.project = Some("synthetic-abc123".into());
    message.project_name = Some("Synthetic".into());
    message.url = Some("https://hotsheet.invalid/t/HS2-AAAAAA".into());
    message.ticket = Some(TicketFacts {
        slug: "HS2-AAAAAA".into(),
        title: Some("Synthetic ticket".into()),
        status: Some("completed".into()),
        previous_status: Some("started".into()),
        tags: vec!["synthetic".into()],
        ..TicketFacts::default()
    });
    message
}

fn resolved(value: Value) -> Resolved {
    Resolved(serde_json::from_value(value).expect("settings"))
}

type Delivered = Result<Option<String>, DeliveryError>;

/// Delivers `message` with `notifier` once per reply, against a fresh loopback server
/// whose URL `settings` receives, and returns each outcome with the requests the server saw.
fn deliver_each(
    notifier: &dyn Notifier,
    message: &Message,
    replies: &[&'static str],
    settings: impl Fn(&str) -> Resolved,
) -> (Vec<Delivered>, Vec<String>) {
    let (url, server) = serve_replies(replies);
    let rendered = render(message, &notifier.descriptor().capabilities);
    let outcomes = replies
        .iter()
        .map(|_| notifier.deliver("team", &rendered, &settings(&url)))
        .collect();
    (outcomes, server.join().expect("server"))
}

#[test]
fn hs2_mszsq8_describe_advertises_the_builtins_unchanged() {
    hotsheet_notifiers::install();
    for wire in WIRES {
        let f = fixture(wire);
        let served: Vec<_> = describe(&f.host, PLUGIN, &NotifierSource::BuiltIn)
            .expect("describe")
            .iter()
            .map(|notifier| notifier.descriptor().clone())
            .collect();
        assert_eq!(served, Registry::builtin_only().descriptors(), "{wire:?}");
        assert!(
            describe(&f.host, PLUGIN, &NotifierSource::BuiltIn)
                .expect("describe")
                .iter()
                .all(|notifier| notifier.plugin() == PLUGIN)
        );
        f.host.shutdown_all();
    }
}

/// The signed webhook request, success and each failure class match in-process delivery.
#[test]
fn hs2_mszsq8_webhook_delivers_and_fails_like_the_builtin() {
    hotsheet_notifiers::install();
    let replies = [OK_EMPTY, UNAVAILABLE, BAD_REQUEST];
    let settings = |url: &str| {
        resolved(json!({
            "url": format!("{url}/hook"),
            "method": "PUT",
            "signing_secret": "synthetic-signing-secret",
        }))
    };
    let message = rich_message();
    let native = webhook::Webhook::live();
    let (expected, expected_requests) = deliver_each(&native, &message, &replies, settings);
    assert_eq!(expected[0], Ok(None));
    assert!(expected[1].as_ref().is_err_and(|e| e.retryable));
    assert!(expected[2].as_ref().is_err_and(|e| !e.retryable));
    for wire in WIRES {
        let f = fixture(wire);
        let notifier = plugin_notifier(&f, "webhook");
        let (outcomes, requests) = deliver_each(&notifier, &message, &replies, settings);
        assert_eq!(outcomes, expected, "{wire:?}");
        assert_eq!(requests.len(), expected_requests.len());
        for (seen, wanted) in requests.iter().zip(&expected_requests) {
            assert_eq!(normalized(seen), normalized(wanted), "{wire:?}");
            let timestamp: i64 = header(seen, "x-hotsheet-timestamp")
                .expect("timestamp")
                .parse()
                .expect("number");
            let body = seen.split_once("\r\n\r\n").expect("body").1;
            assert_eq!(
                header(seen, "x-hotsheet-signature"),
                Some(
                    webhook::signature("synthetic-signing-secret", timestamp, body.as_bytes())
                        .as_str()
                ),
                "{wire:?}"
            );
        }
        f.host.shutdown_all();
    }
}

/// ntfy carries the token, tags, click URL and an attachment's bytes, and returns the
/// provider's message id, exactly as in process.
#[test]
fn hs2_mszsq8_ntfy_request_and_provider_id_match_the_builtin() {
    hotsheet_notifiers::install();
    let replies = [OK_ID, BAD_REQUEST];
    let settings = |url: &str| {
        resolved(json!({
            "server": url,
            "topic": "synthetic-topic",
            "token": "synthetic-token",
            "tags": ["hotsheet"],
        }))
    };
    let mut message = rich_message();
    message.attachments = vec![Attachment {
        name: "shot.png".into(),
        content_type: "image/png".into(),
        bytes: vec![0x89, b'P', b'N', b'G', 0, 1, 2, 255],
    }];
    let native = ntfy::Ntfy::live();
    let (expected, expected_requests) = deliver_each(&native, &message, &replies, settings);
    assert_eq!(expected[0], Ok(Some("n1".to_string())));
    for wire in WIRES {
        let f = fixture(wire);
        let notifier = plugin_notifier(&f, "ntfy");
        let (outcomes, requests) = deliver_each(&notifier, &message, &replies, settings);
        assert_eq!(outcomes, expected, "{wire:?}");
        let normalize = |all: &[String]| all.iter().map(|r| normalized(r)).collect::<Vec<_>>();
        assert_eq!(
            normalize(&requests),
            normalize(&expected_requests),
            "{wire:?}"
        );
        f.host.shutdown_all();
    }
}

/// Settings the notifier itself rejects fail permanently with the same text; nothing is
/// sent.
#[test]
fn hs2_mszsq8_invalid_settings_fail_permanently_like_the_builtin() {
    hotsheet_notifiers::install();
    let message = Message::new(EventKind::Test, "Test");
    let native = webhook::Webhook::live();
    let rendered = render(&message, &native.descriptor().capabilities);
    let empty = Resolved::default();
    let expected = native.deliver("team", &rendered, &empty);
    assert!(expected.as_ref().is_err_and(|e| !e.retryable));
    for wire in WIRES {
        let f = fixture(wire);
        let notifier = plugin_notifier(&f, "webhook");
        assert_eq!(
            notifier.deliver("team", &rendered, &empty),
            expected,
            "{wire:?}"
        );
        f.host.shutdown_all();
    }
}

/// The supervisor's trust gate applies: a package changed after approval never starts,
/// and its notifier fails permanently instead of delivering.
#[test]
fn hs2_mszsq8_a_changed_package_is_refused() {
    hotsheet_notifiers::install();
    let f = fixture(Wire::Json);
    let notifier = plugin_notifier(&f, "webhook");
    f.host.stop(PLUGIN);
    std::fs::write(f.dir.join("extra.txt"), "changed after approval").expect("edit");
    let rendered = render(
        &Message::new(EventKind::Test, "Test"),
        &notifier.descriptor().capabilities,
    );
    let error = notifier
        .deliver(
            "team",
            &rendered,
            &resolved(json!({"url": "http://127.0.0.1:9/hook"})),
        )
        .expect_err("refused");
    assert!(
        error.message.starts_with("notifier plugin notifiers:"),
        "{error}"
    );
    assert!(
        !matches!(f.host.status(PLUGIN), Some(PluginStatus::Running { .. })),
        "{:?}",
        f.host.status(PLUGIN)
    );
    f.host.shutdown_all();
}

/// The dispatcher's own flow runs unchanged on a plugin notifier: settings resolution from
/// the key registry, a retried 503, then a recorded delivery.
#[test]
fn hs2_mszsq8_dispatcher_retries_and_records_through_the_plugin() {
    hotsheet_notifiers::install();
    for wire in WIRES {
        let f = fixture(wire);
        let served: Vec<Arc<dyn Notifier>> = describe(&f.host, PLUGIN, &NotifierSource::BuiltIn)
            .expect("describe")
            .into_iter()
            .map(|notifier| Arc::new(notifier) as Arc<dyn Notifier>)
            .collect();
        let registry = Arc::new(Registry::with_builtins(served, None, Arc::new(LiveRunner)));
        let (url, server) = serve_replies(&[UNAVAILABLE, OK_ID]);
        let mut secrets = BTreeMap::new();
        secrets.insert("ntfy-token".to_string(), "synthetic-token".to_string());
        let sleeps = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&sleeps);
        let dispatcher = Dispatcher::new(registry, Arc::new(secrets), None).with_retry(
            hotsheet_notify::dispatch::RetryPolicy {
                backoff: vec![Duration::from_millis(1)],
            },
            Arc::new(move |delay| {
                recorded
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(delay);
            }),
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
            .deliver_to(&config, "phone", &rich_message())
            .expect("known channel");
        assert_eq!(record.outcome, Outcome::Delivered, "{wire:?}: {record:?}");
        assert_eq!(record.attempts, 2);
        assert_eq!(record.provider_id.as_deref(), Some("n1"));
        assert_eq!(record.error, None);
        assert_eq!(sleeps.lock().map(|s| s.len()).unwrap_or_default(), 1);
        let requests = server.join().expect("server");
        assert!(
            requests
                .iter()
                .all(|r| header(r, "authorization") == Some("Bearer synthetic-token")),
            "{requests:?}"
        );
        f.host.shutdown_all();
    }
}
