#![cfg(unix)] // A `cat` PTY fixture.

//! HS2-KY2BV7: a device certificate's long-lived streams over the real mTLS listener end
//! promptly once the certificate is revoked, as a browser session's do. The change socket
//! (`/ws/sync`), a real-time channel socket (`/rt/{channel}/ws`) and a terminal attach each
//! close within the one-second recheck; a terminal attach also ends when the certificate is
//! made read-only, while a read-only change socket keeps running. Synthetic data only.

use std::io::BufReader;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use hotsheet_tls::{DeviceRole, Paths, init_ca, issue_device, revoke_device, set_device_role};
use rustls::RootCertStore;
use rustls::pki_types::ServerName;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const SECRET: &str = "synthetic-stream-secret";

type Tls = tokio_rustls::client::TlsStream<tokio::net::TcpStream>;
type Socket = tokio_tungstenite::WebSocketStream<Tls>;

struct Host {
    _dir: tempfile::TempDir,
    addr: std::net::SocketAddr,
    paths: Paths,
    workdir: String,
    state: AppState,
}

async fn boot() -> Host {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_remote_listener();
    let paths = Paths::at(dir.path().join("tls"));
    init_ca(&paths, &[]).unwrap();
    let config = hotsheet_server::tls::build_server_config(&paths).unwrap();
    let acl_file = paths.acl();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = app(state.clone());
    tokio::spawn(async move {
        hotsheet_server::tls::serve_tls_with_acl(
            listener,
            router,
            config,
            Some(acl_file),
            std::future::pending(),
        )
        .await
        .unwrap();
    });
    let workdir = dir.path().join("checkout");
    std::fs::create_dir_all(&workdir).unwrap();
    let workdir = hotsheet_sync::paths::canonicalize(&workdir)
        .unwrap()
        .display()
        .to_string();
    Host {
        _dir: dir,
        addr,
        paths,
        workdir,
        state,
    }
}

fn client_config(paths: &Paths, device: &hotsheet_tls::DeviceCert) -> rustls::ClientConfig {
    let mut roots = RootCertStore::empty();
    let mut reader = BufReader::new(std::fs::File::open(paths.ca_cert()).unwrap());
    for cert in rustls_pemfile::certs(&mut reader) {
        roots.add(cert.unwrap()).unwrap();
    }
    let chain = rustls_pemfile::certs(&mut BufReader::new(device.cert_pem.as_bytes()))
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let key = rustls_pemfile::private_key(&mut BufReader::new(device.key_pem.expose().as_bytes()))
        .unwrap()
        .unwrap();
    rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_client_auth_cert(chain, key)
        .unwrap()
}

async fn connect(host: &Host, device: &hotsheet_tls::DeviceCert) -> Tls {
    let connector = TlsConnector::from(Arc::new(client_config(&host.paths, device)));
    let tcp = tokio::net::TcpStream::connect(host.addr).await.unwrap();
    connector
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap()
}

/// `POST path` with a JSON body over its own connection; the raw response.
async fn post(host: &Host, device: &hotsheet_tls::DeviceCert, path: &str, body: &str) -> String {
    let mut tls = connect(host, device).await;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    tls.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let _ = tls.read_to_end(&mut response).await;
    String::from_utf8_lossy(&response).into_owned()
}

async fn open_socket(host: &Host, device: &hotsheet_tls::DeviceCert, path: &str) -> Socket {
    let request = format!("wss://localhost{path}")
        .into_client_request()
        .unwrap();
    let tls = connect(host, device).await;
    tokio_tungstenite::client_async(request, tls)
        .await
        .unwrap_or_else(|error| panic!("{path}: {error:?}"))
        .0
}

/// Whether the socket ends (closes, errors or is dropped) within `limit`.
async fn ends_within(socket: &mut Socket, limit: Duration) -> bool {
    tokio::time::timeout(limit, async {
        loop {
            match socket.next().await {
                None | Some(Err(_)) => return,
                Some(Ok(message)) if message.is_close() => return,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .is_ok()
}

async fn realtime_socket(host: &Host, device: &hotsheet_tls::DeviceCert) -> Socket {
    let mut socket = open_socket(host, device, "/rt/tickets/ws").await;
    socket
        .send(Message::Text(
            json!({"type": "hello", "protocol": 1, "topics": ["changes"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let welcome = loop {
        if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
            break serde_json::from_str::<serde_json::Value>(&text).unwrap();
        }
    };
    assert_eq!(welcome["type"], "welcome", "{welcome}");
    socket
}

async fn attached_terminal(host: &Host, device: &hotsheet_tls::DeviceCert, id: &str) -> Socket {
    let launch = json!({"id": id, "command": "cat", "cwd": host.workdir}).to_string();
    let opened = post(host, device, "/terminals", &launch).await;
    assert!(opened.starts_with("HTTP/1.1 200"), "{opened}");
    let mut socket = open_socket(
        host,
        device,
        &format!("/terminals/{id}/attach?replay_protocol=2"),
    )
    .await;
    // The attach is live: input reaches the PTY and its echo streams back.
    socket
        .send(Message::Text("certificate-echo-marker\n".into()))
        .await
        .unwrap();
    let echoed = tokio::time::timeout(Duration::from_secs(10), async {
        let mut output = Vec::new();
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Binary(bytes) = message {
                output.extend_from_slice(&bytes);
                if String::from_utf8_lossy(&output).contains("certificate-echo-marker") {
                    return true;
                }
            }
        }
        false
    })
    .await;
    assert_eq!(echoed, Ok(true), "the PTY did not echo input");
    socket
}

/// The recheck runs every second; allow scheduling slack on a loaded machine.
const WINDOW: Duration = Duration::from_secs(5);

#[tokio::test]
async fn hs2_5k3xfw_revoked_certificate_cannot_replay_scoped_permissions() {
    use hotsheet_aitools::{PermissionAsk, PermissionDecision};
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    use serde_json::Value;

    let host = boot().await;
    let checkout = CheckoutRegistry::new(host._dir.path().join("home/checkouts.json"))
        .register(std::path::Path::new(&host.workdir), None, None, vec![])
        .unwrap();
    let reader = issue_device(&host.paths, "reader").unwrap();
    set_device_role(&host.paths, "reader", DeviceRole::ReadOnly).unwrap();
    let revoked = issue_device(&host.paths, "revoked").unwrap();
    set_device_role(&host.paths, "revoked", DeviceRole::ReadOnly).unwrap();
    let path = format!("/rt/host/ws?checkout={}", checkout.id);
    let mut observer = open_socket(&host, &reader, &path).await;
    let mut late = open_socket(&host, &revoked, &path).await;
    observer
        .send(Message::Text(
            json!({"type":"hello","protocol":1,"topics":["permissions"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let next_json =
        |message: Message| serde_json::from_str::<Value>(message.to_text().unwrap()).unwrap();
    let welcome = next_json(
        tokio::time::timeout(WINDOW, observer.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(welcome["type"], "welcome");

    let permissions = host.state.permission_bridge();
    let ask = tokio::spawn(async move {
        permissions
            .request_timeout_with_pending_async(
                PermissionAsk {
                    project: checkout.permission_identity(),
                    connection: "synthetic-certificate".into(),
                    tool: "Bash".into(),
                    action: "echo synthetic-certificate-permission".into(),
                    agent: None,
                },
                WINDOW,
                PermissionDecision::Deny,
                |_| {},
                |_| {},
            )
            .await
    });
    let granted = next_json(
        tokio::time::timeout(WINDOW, observer.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(granted["topic"], "permissions");
    assert_eq!(granted["data"]["kind"], "permission_asked");

    revoke_device(&host.paths, "revoked").unwrap();
    let _ = late
        .send(Message::Text(
            json!({
                "type": "hello", "protocol": 1, "topics": ["permissions"],
                "resume": {"epoch": welcome["epoch"], "after": welcome["seq"]},
            })
            .to_string()
            .into(),
        ))
        .await;
    tokio::time::timeout(WINDOW, async {
        while let Some(Ok(message)) = late.next().await {
            if message.is_close() {
                break;
            }
            if message.is_text() {
                assert_ne!(
                    next_json(message)["topic"],
                    "permissions",
                    "revoked certificate received a private replay"
                );
            }
        }
    })
    .await
    .expect("the revoked certificate is disconnected");
    ask.abort();
}

#[tokio::test]
async fn hs2_ky2bv7_revoking_a_certificate_ends_its_open_streams() {
    let host = boot().await;
    let device = issue_device(&host.paths, "desktop").unwrap();
    set_device_role(&host.paths, "desktop", DeviceRole::ReadWrite).unwrap();
    let bystander = issue_device(&host.paths, "phone").unwrap();
    set_device_role(&host.paths, "phone", DeviceRole::ReadWrite).unwrap();

    let mut sync = open_socket(&host, &device, "/ws/sync").await;
    let mut realtime = realtime_socket(&host, &device).await;
    let mut terminal = attached_terminal(&host, &device, "revoked-cat").await;
    let mut other = open_socket(&host, &bystander, "/ws/sync").await;

    revoke_device(&host.paths, "desktop").unwrap();
    assert!(
        ends_within(&mut sync, WINDOW).await,
        "the sync socket stays open"
    );
    assert!(
        ends_within(&mut realtime, WINDOW).await,
        "the real-time socket stays open"
    );
    assert!(
        ends_within(&mut terminal, WINDOW).await,
        "the terminal attach stays open"
    );
    // Terminal input is gone with the socket.
    assert!(
        terminal
            .send(Message::Text("after-revoke\n".into()))
            .await
            .is_err()
            || ends_within(&mut terminal, Duration::from_millis(10)).await
    );
    // Another device's stream is untouched.
    assert!(
        !ends_within(&mut other, Duration::from_secs(2)).await,
        "an unrelated certificate's stream ended"
    );
}

#[tokio::test]
async fn hs2_ky2bv7_a_read_only_certificate_loses_its_terminal_but_keeps_reading() {
    let host = boot().await;
    let device = issue_device(&host.paths, "laptop").unwrap();
    set_device_role(&host.paths, "laptop", DeviceRole::ReadWrite).unwrap();
    let mut sync = open_socket(&host, &device, "/ws/sync").await;
    let mut terminal = attached_terminal(&host, &device, "downgraded-cat").await;

    set_device_role(&host.paths, "laptop", DeviceRole::ReadOnly).unwrap();
    assert!(
        ends_within(&mut terminal, WINDOW).await,
        "a read-only certificate keeps driving the terminal"
    );
    assert!(
        !ends_within(&mut sync, Duration::from_secs(2)).await,
        "a read-only certificate may keep its change stream"
    );
    set_device_role(&host.paths, "laptop", DeviceRole::Deny).unwrap();
    assert!(
        ends_within(&mut sync, WINDOW).await,
        "a denied certificate keeps its stream"
    );
}

/// HS2-RK9DY5: a read-only device certificate naming a registered checkout follows its worker
/// views on the `tickets` channel (and no machine-local topic); a denied one loses the socket.
#[tokio::test]
async fn hs2_rk9dy5_a_read_only_certificate_follows_worker_views_until_denied() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    use serde_json::Value;

    let host = boot().await;
    assert!(
        hotsheet_ticketing::git::launch("git")
            .args(["init", "-q", &host.workdir])
            .status()
            .unwrap()
            .success()
    );
    let checkout = CheckoutRegistry::new(host._dir.path().join("home/checkouts.json"))
        .register(
            std::path::Path::new(&host.workdir),
            None,
            None,
            vec![host._dir.path().join("store")],
        )
        .unwrap();
    let topic = format!(
        "checkout_workers:{}",
        checkout.default_source.clone().unwrap()
    );
    let reader = issue_device(&host.paths, "reader").unwrap();
    set_device_role(&host.paths, "reader", DeviceRole::ReadOnly).unwrap();
    let mut socket = open_socket(
        &host,
        &reader,
        &format!("/rt/tickets/ws?checkout={}", checkout.id),
    )
    .await;
    socket
        .send(Message::Text(
            json!({"type":"hello","protocol":1,"topics":[topic, "orchestration_timeline"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let mut frames = Vec::new();
    while frames.len() < 2 {
        let frame = tokio::time::timeout(Duration::from_secs(20), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Text(text) = frame {
            frames.push(serde_json::from_str::<Value>(&text).unwrap());
        }
    }
    assert_eq!(frames[0]["type"], "welcome");
    assert_eq!(frames[0]["available_topics"], json!(["checkout_workers"]));
    assert_eq!(frames[1]["topic"], topic.as_str(), "{}", frames[1]);
    assert_eq!(frames[1]["data"]["state"], "ready");
    assert_eq!(
        frames[1]["data"]["view"]["project_id"],
        checkout.id.as_str()
    );

    set_device_role(&host.paths, "reader", DeviceRole::Deny).unwrap();
    assert!(
        ends_within(&mut socket, WINDOW).await,
        "a denied certificate keeps following worker views"
    );
}
