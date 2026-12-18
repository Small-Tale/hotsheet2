//! End-to-end mutual-TLS handshake test (HS2-VT3JMF): boot the real `serve_tls` loop on an
//! ephemeral port and prove the security contract over a live socket —
//! a client with a CA-issued device cert gets a 200; a client with **no** client cert is
//! rejected at the handshake; a **revoked** device is rejected too.

use std::io::BufReader;
use std::sync::Arc;

use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use hotsheet_tls::{DeviceRole, Paths, init_ca, issue_device, revoke_device, set_device_role};
use rustls::RootCertStore;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsConnector;

const SECRET: &str = "test-secret";

/// Boot a real mTLS server on an ephemeral port; returns its addr + the tls Paths.
async fn boot() -> (tempfile::TempDir, std::net::SocketAddr, Paths) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_remote_listener();
    let paths = Paths::at(dir.path().join("tls"));
    init_ca(&paths, &[]).unwrap(); // server cert covers localhost + 127.0.0.1

    let config = hotsheet_server::tls::build_server_config(&paths).unwrap();
    let acl_file = paths.acl();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        // Never-resolving shutdown: the task is dropped when the test ends.
        hotsheet_server::tls::serve_tls_with_acl(
            listener,
            app(state),
            config,
            Some(acl_file),
            std::future::pending(),
        )
        .await
        .unwrap();
    });
    (dir, addr, paths)
}

async fn request(
    addr: std::net::SocketAddr,
    config: rustls::ClientConfig,
    raw: &[u8],
) -> anyhow::Result<String> {
    let connector = TlsConnector::from(Arc::new(config));
    let tcp = tokio::net::TcpStream::connect(addr).await?;
    let server_name = ServerName::try_from("localhost").unwrap();
    let mut tls = connector.connect(server_name, tcp).await?;
    tls.write_all(raw).await?;
    let mut buf = Vec::new();
    tls.read_to_end(&mut buf).await?;
    Ok(String::from_utf8_lossy(&buf).to_string())
}

fn root_store(paths: &Paths) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    let mut r = BufReader::new(std::fs::File::open(paths.ca_cert()).unwrap());
    for c in rustls_pemfile::certs(&mut r) {
        roots.add(c.unwrap()).unwrap();
    }
    roots
}

fn client_identity(
    cert_pem: &str,
    key_pem: &str,
) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
    let certs = rustls_pemfile::certs(&mut BufReader::new(cert_pem.as_bytes()))
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let key = rustls_pemfile::private_key(&mut BufReader::new(key_pem.as_bytes()))
        .unwrap()
        .unwrap();
    (certs, key)
}

/// Connect with the given rustls client config and return the raw HTTP response to
/// `GET /health`, or an error if the TLS handshake failed.
async fn get_health(
    addr: std::net::SocketAddr,
    config: rustls::ClientConfig,
) -> anyhow::Result<String> {
    request(
        addr,
        config,
        b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await
}

fn client_config(paths: &Paths, dev: &hotsheet_tls::DeviceCert) -> rustls::ClientConfig {
    let (chain, key) = client_identity(&dev.cert_pem, dev.key_pem.expose());
    rustls::ClientConfig::builder()
        .with_root_certificates(root_store(paths))
        .with_client_auth_cert(chain, key)
        .unwrap()
}

#[tokio::test]
async fn hs2_w4jjje_https_accepts_no_client_cert_but_requires_application_auth() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_remote_listener();
    let paths = Paths::at(dir.path().join("tls"));
    assert!(hotsheet_server::tls::build_https_server_config(&paths).is_err());
    init_ca(&paths, &[]).unwrap();
    let config = hotsheet_server::tls::build_https_server_config(&paths).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        hotsheet_server::tls::serve_tls_with_acl(
            listener,
            app(state),
            config,
            None,
            std::future::pending(),
        )
        .await
        .unwrap();
    });
    let anonymous = || {
        rustls::ClientConfig::builder()
            .with_root_certificates(root_store(&paths))
            .with_no_client_auth()
    };
    let health = get_health(addr, anonymous()).await.unwrap();
    assert!(health.contains("200 OK"), "{health}");
    let denied = request(
        addr,
        anonymous(),
        b"GET /checkouts HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await
    .unwrap();
    assert!(denied.contains("401 Unauthorized"), "{denied}");
}

#[tokio::test]
async fn a_ca_issued_client_cert_gets_in_and_no_cert_or_revoked_is_rejected() {
    let (_d, addr, paths) = boot().await;
    let roots = root_store(&paths);

    // (1) A client presenting a CA-issued device cert completes the handshake and gets 200.
    let dev = issue_device(&paths, "laptop").unwrap();
    let (chain, key) = client_identity(&dev.cert_pem, dev.key_pem.expose());
    let good = rustls::ClientConfig::builder()
        .with_root_certificates(roots.clone())
        .with_client_auth_cert(chain, key)
        .unwrap();
    let resp = get_health(addr, good)
        .await
        .expect("valid client cert should connect");
    assert!(resp.contains("200 OK"), "expected 200, got:\n{resp}");
    assert!(resp.contains("\"status\":\"ok\""));

    // (2) A client with NO client cert is rejected — the server requires mutual auth.
    let anon = rustls::ClientConfig::builder()
        .with_root_certificates(roots.clone())
        .with_no_client_auth();
    assert!(
        get_health(addr, anon).await.is_err(),
        "a client with no certificate must be rejected"
    );

    // (3) Revocation is LIVE (HS2-MPC0QF): revoke the device, then reconnect to the SAME
    // already-running server — no restart, no config rebuild — and it's rejected because the
    // verifier re-reads the revocation file per handshake.
    revoke_device(&paths, "laptop").unwrap();
    let (chain, key) = client_identity(&dev.cert_pem, dev.key_pem.expose());
    let revoked_client = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_client_auth_cert(chain, key)
        .unwrap();
    assert!(
        get_health(addr, revoked_client).await.is_err(),
        "a revoked device must be rejected live, without restarting the server"
    );
}

#[tokio::test]
async fn explicit_acl_is_live_and_enforces_read_only_read_write_and_unknown() {
    let (_d, addr, paths) = boot().await;
    let reader = issue_device(&paths, "reader").unwrap();
    let writer = issue_device(&paths, "writer").unwrap();
    let unknown = issue_device(&paths, "unknown").unwrap();
    set_device_role(&paths, "reader", DeviceRole::ReadOnly).unwrap();
    set_device_role(&paths, "writer", DeviceRole::ReadWrite).unwrap();

    let health = get_health(addr, client_config(&paths, &reader))
        .await
        .unwrap();
    assert!(health.contains("200 OK"));
    let body = r#"{"title":"ACL write","category":"bug"}"#;
    let create = format!(
        "POST /tickets HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let denied = request(addr, client_config(&paths, &reader), create.as_bytes())
        .await
        .unwrap();
    assert!(denied.contains("403 Forbidden"), "{denied}");
    let allowed = request(addr, client_config(&paths, &writer), create.as_bytes())
        .await
        .unwrap();
    assert!(allowed.contains("201 Created"), "{allowed}");
    let denied_unknown = get_health(addr, client_config(&paths, &unknown))
        .await
        .unwrap();
    assert!(denied_unknown.contains("403 Forbidden"), "{denied_unknown}");
}

type Tls = tokio_rustls::client::TlsStream<tokio::net::TcpStream>;

/// Read one HTTP/1.1 response from a kept-alive connection: its status, with the body
/// (`Content-Length` or chunked) consumed so the connection can carry the next request.
async fn read_response(tls: &mut Tls) -> u16 {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        assert_eq!(tls.read(&mut byte).await.unwrap(), 1, "connection closed");
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).to_ascii_lowercase();
    let status: u16 = head.split(' ').nth(1).unwrap().parse().unwrap();
    let header = |name: &str| {
        head.lines()
            .find_map(|line| line.strip_prefix(&format!("{name}: ")))
            .map(str::trim)
            .map(str::to_owned)
    };
    if let Some(length) = header("content-length") {
        let mut body = vec![0u8; length.parse().unwrap()];
        tls.read_exact(&mut body).await.unwrap();
    } else if header("transfer-encoding").as_deref() == Some("chunked") {
        loop {
            let mut line = Vec::new();
            while !line.ends_with(b"\r\n") {
                tls.read_exact(&mut byte).await.unwrap();
                line.push(byte[0]);
            }
            let size = usize::from_str_radix(String::from_utf8_lossy(&line).trim(), 16).unwrap();
            let mut chunk = vec![0u8; size + 2];
            tls.read_exact(&mut chunk).await.unwrap();
            if size == 0 {
                break;
            }
        }
    }
    status
}

/// `POST /tickets` with `title` on the kept-alive connection; the HTTP status.
async fn post_ticket(tls: &mut Tls, title: &str) -> u16 {
    let body = format!(r#"{{"title":"{title}","category":"bug"}}"#);
    let request = format!(
        "POST /tickets HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    tls.write_all(request.as_bytes()).await.unwrap();
    read_response(tls).await
}

/// HS2-5EWGT1: a role change applies to the next request on an already-open keep-alive
/// connection, not only to the next connection; so does a revocation.
#[tokio::test]
async fn hs2_5ewgt1_a_role_change_applies_to_the_next_request_on_an_open_connection() {
    let (_d, addr, paths) = boot().await;
    let device = issue_device(&paths, "desktop").unwrap();
    set_device_role(&paths, "desktop", DeviceRole::ReadWrite).unwrap();
    let connector = TlsConnector::from(Arc::new(client_config(&paths, &device)));
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut tls = connector
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();

    assert_eq!(post_ticket(&mut tls, "before").await, 201);
    set_device_role(&paths, "desktop", DeviceRole::ReadOnly).unwrap();
    assert_eq!(
        post_ticket(&mut tls, "after read-only").await,
        403,
        "the same connection is read-only at once"
    );
    set_device_role(&paths, "desktop", DeviceRole::ReadWrite).unwrap();
    assert_eq!(post_ticket(&mut tls, "write again").await, 201);
    revoke_device(&paths, "desktop").unwrap();
    assert_eq!(
        post_ticket(&mut tls, "after revoke").await,
        403,
        "a revoked certificate is refused on its open connection"
    );
}

/// HS2-QGDQRV (maintainer choice 1) over a live mTLS socket: a read-write device certificate
/// is refused a host-acting route with `host_access_required`, yet registers a checkout, which
/// only records paths. `tests/remote_host_access.rs` covers every host route.
#[tokio::test]
async fn hs2_qgdqrv_a_device_certificate_registers_a_checkout_but_gets_no_host_action() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_checkout_registry(dir.path().join("home/checkouts.json"))
        .with_remote_listener();
    let paths = Paths::at(dir.path().join("tls"));
    init_ca(&paths, &[]).unwrap();
    let config = hotsheet_server::tls::build_server_config(&paths).unwrap();
    let acl_file = paths.acl();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        hotsheet_server::tls::serve_tls_with_acl(
            listener,
            app(state),
            config,
            Some(acl_file),
            std::future::pending(),
        )
        .await
        .unwrap();
    });
    let device = issue_device(&paths, "remote-cli").unwrap();
    set_device_role(&paths, "remote-cli", DeviceRole::ReadWrite).unwrap();
    let post = |path: &str, body: serde_json::Value| {
        let body = body.to_string();
        format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };

    let refused = request(
        addr,
        client_config(&paths, &device),
        post(
            "/checkouts/missing-checkout/repository/files/action",
            serde_json::json!({ "path": "README.md", "action": "open" }),
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    assert!(refused.contains("403 Forbidden"), "{refused}");
    assert!(refused.contains("host_access_required"), "{refused}");

    let root = dir.path().join("remote-cli-checkout");
    std::fs::create_dir_all(&root).unwrap();
    let registered = request(
        addr,
        client_config(&paths, &device),
        post(
            "/checkouts",
            serde_json::json!({ "root": root, "alias": "remote-cli" }),
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    assert!(registered.contains("201 Created"), "{registered}");
}

#[tokio::test]
async fn shutdown_stops_accepting_then_drains_open_tls_connections() {
    // HS2-W1KJR4: the mTLS tier drains like plaintext — stop accepting, let in-flight
    // requests finish, and return only once every tracked connection has closed.
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into()).unwrap();
    let paths = Paths::at(dir.path().join("tls"));
    init_ca(&paths, &[]).unwrap();
    let config = hotsheet_server::tls::build_server_config(&paths).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stopping = state.clone();
    let serve = tokio::spawn(hotsheet_server::tls::serve_tls_with_acl(
        listener,
        app(state.clone()),
        config,
        None,
        async move { stopping.stopping().await },
    ));
    let dev = issue_device(&paths, "laptop").unwrap();

    // A request whose body has not finished arriving keeps its connection in flight.
    let connector = TlsConnector::from(Arc::new(client_config(&paths, &dev)));
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut stuck = connector
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    let body = br#"{"connection":"c","tool":"Bash","action":"ls"}"#;
    let (first, rest) = body.split_at(14);
    let head = format!(
        "POST /permissions/ask HTTP/1.1\r\nHost: localhost\r\nX-Hotsheet-Secret: {SECRET}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stuck.write_all(head.as_bytes()).await.unwrap();
    stuck.write_all(first).await.unwrap();
    stuck.flush().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    state.begin_stopping();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(
        !serve.is_finished(),
        "the drain must wait for the in-flight connection"
    );
    assert!(
        get_health(addr, client_config(&paths, &dev)).await.is_err(),
        "a stopping server must not accept new connections"
    );

    // Completing the request lets it finish (503: the server is stopping) and the drain end.
    stuck.write_all(rest).await.unwrap();
    stuck.flush().await.unwrap();
    let mut reply = Vec::new();
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        stuck.read_to_end(&mut reply),
    )
    .await
    .expect("the stopping server closes the drained connection");
    let reply = String::from_utf8_lossy(&reply);
    assert!(reply.contains(" 503 "), "expected a 503, got:\n{reply}");
    tokio::time::timeout(std::time::Duration::from_secs(5), serve)
        .await
        .expect("the drain completes once connections close")
        .unwrap()
        .unwrap();
}
