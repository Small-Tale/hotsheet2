//! HS2-MSXYJN: device-pulled mTLS certificate renewal over a live `serve_tls` socket.
//!
//! A device asks over its own certificate, the host approves through the owner route, the
//! device collects the new certificate with its old one, and the first handshake with the new
//! certificate retires the old one. Another device gets nothing; a read-only device may still
//! ask; the host leaf is re-signed and served without a restart. All names are synthetic.

use std::io::BufReader;
use std::sync::Arc;

use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use hotsheet_tls::{DeviceRole, Paths, init_ca, issue_device, set_device_role};
use rustls::RootCertStore;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsConnector;

const SECRET: &str = "test-secret";

struct Site {
    _dir: tempfile::TempDir,
    addr: std::net::SocketAddr,
    paths: Paths,
}

async fn boot() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let paths = Paths::at(dir.path().join("tls"));
    init_ca(&paths, &[]).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_remote_auth(dir.path().join("remote-auth.json"))
        .unwrap()
        .with_remote_listener()
        .with_tls_dir(&paths.dir);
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
    Site {
        _dir: dir,
        addr,
        paths,
    }
}

fn roots(paths: &Paths) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    let mut reader = BufReader::new(std::fs::File::open(paths.ca_cert()).unwrap());
    for cert in rustls_pemfile::certs(&mut reader) {
        roots.add(cert.unwrap()).unwrap();
    }
    roots
}

fn identity(cert: &str, key: &str) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
    let certs = rustls_pemfile::certs(&mut BufReader::new(cert.as_bytes()))
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let key = rustls_pemfile::private_key(&mut BufReader::new(key.as_bytes()))
        .unwrap()
        .unwrap();
    (certs, key)
}

fn device(paths: &Paths, cert: &str, key: &str) -> rustls::ClientConfig {
    let (chain, key) = identity(cert, key);
    let mut config = rustls::ClientConfig::builder()
        .with_root_certificates(roots(paths))
        .with_client_auth_cert(chain, key)
        .unwrap();
    // Every call is a full handshake: a resumed session would show the old host leaf.
    config.resumption = rustls::client::Resumption::disabled();
    config
}

/// The host's own CLI-equivalent caller: a device certificate plus the machine secret from
/// loopback, which the owner routes accept as the trusted host.
fn host(paths: &Paths) -> rustls::ClientConfig {
    let admin = match issue_device(paths, "host-admin") {
        Ok(admin) => admin,
        Err(_) => panic!("host-admin is issued once per site"),
    };
    device(paths, &admin.cert_pem, admin.key_pem.expose())
}

/// One request; returns the status code, the server certificate fingerprint and the body.
async fn call(
    site: &Site,
    config: rustls::ClientConfig,
    method: &str,
    path: &str,
    secret: bool,
) -> anyhow::Result<(u16, String, Value)> {
    let (status, server, _, body) = exchange(site, config, method, path, secret).await?;
    Ok((status, server, body))
}

/// [`call`], also returning the response head's header lines, lowercased.
async fn exchange(
    site: &Site,
    config: rustls::ClientConfig,
    method: &str,
    path: &str,
    secret: bool,
) -> anyhow::Result<(u16, String, String, Value)> {
    let connector = TlsConnector::from(Arc::new(config));
    let tcp = tokio::net::TcpStream::connect(site.addr).await?;
    let mut tls = connector
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await?;
    let server =
        hotsheet_tls::fingerprint_of_der(tls.get_ref().1.peer_certificates().unwrap()[0].as_ref());
    let auth = if secret {
        format!("X-Hotsheet-Secret: {SECRET}\r\n")
    } else {
        String::new()
    };
    let raw = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{auth}Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    tls.write_all(raw.as_bytes()).await?;
    let mut buffer = Vec::new();
    // A refused handshake surfaces on the first read under TLS 1.3.
    tls.read_to_end(&mut buffer).await?;
    let text = String::from_utf8_lossy(&buffer).to_string();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let head = head.to_ascii_lowercase();
    // Chunked bodies: keep the JSON object between the first `{` and the last `}`.
    let json = match (body.find('{'), body.rfind('}')) {
        (Some(start), Some(end)) => serde_json::from_str(&body[start..=end]).unwrap_or(Value::Null),
        _ => Value::Null,
    };
    Ok((status, server, head, json))
}

#[tokio::test]
async fn hs2_msxyjn_a_device_asks_the_host_approves_and_the_device_collects() {
    let site = boot().await;
    let host = host(&site.paths);
    let old = issue_device(&site.paths, "desk").unwrap();
    let other = issue_device(&site.paths, "other").unwrap();
    let desk = || device(&site.paths, &old.cert_pem, old.key_pem.expose());

    let (status, _, body) = call(&site, desk(), "GET", "/cert-renewal", false)
        .await
        .unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["name"], "desk");
    assert_eq!(body["state"], "ok");
    assert_eq!(body["ready"], false);

    // Nothing waits yet.
    let (status, _, body) = call(&site, desk(), "POST", "/cert-renewal/fetch", false)
        .await
        .unwrap();
    assert_eq!((status, body["code"].as_str()), (409, Some("no_renewal")));

    let (status, _, body) = call(&site, desk(), "POST", "/cert-renewal", false)
        .await
        .unwrap();
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["state"], "renewal_requested");

    // The host sees the request beside its paired sessions.
    let (status, _, list) = call(&site, host.clone(), "GET", "/remote-auth/owner", true)
        .await
        .unwrap();
    assert_eq!(status, 200, "{list}");
    let row = list["certificates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "desk")
        .unwrap()
        .clone();
    assert_eq!(row["state"], "renewal_requested");
    assert!(row.get("key_pem").is_none());
    assert_eq!(list["host_certificate"]["state"], "ok");

    // A device cannot approve itself: the owner routes need the trusted host.
    let (status, _, _) = call(
        &site,
        desk(),
        "POST",
        "/remote-auth/owner/certificates/desk/renew",
        false,
    )
    .await
    .unwrap();
    assert_eq!(status, 401);
    let (status, _, approved) = call(
        &site,
        host.clone(),
        "POST",
        "/remote-auth/owner/certificates/desk/renew",
        true,
    )
    .await
    .unwrap();
    assert_eq!(status, 200, "{approved}");
    assert_eq!(approved["state"], "awaiting_device");
    let (status, _, _) = call(
        &site,
        host.clone(),
        "POST",
        "/remote-auth/owner/certificates/..%2Fescape/renew",
        true,
    )
    .await
    .unwrap();
    assert_eq!(status, 404);

    // Another device collects nothing; the old leaf still works and collects.
    let other_config = device(&site.paths, &other.cert_pem, other.key_pem.expose());
    let (status, _, _) = call(&site, other_config, "POST", "/cert-renewal/fetch", false)
        .await
        .unwrap();
    assert_eq!(status, 409);
    let (status, _, ready) = call(&site, desk(), "GET", "/cert-renewal", false)
        .await
        .unwrap();
    assert_eq!((status, ready["ready"].as_bool()), (200, Some(true)));
    let (status, _, renewed) = call(&site, desk(), "POST", "/cert-renewal/fetch", false)
        .await
        .unwrap();
    assert_eq!(status, 200, "{renewed}");
    assert_eq!(renewed["fingerprint"], approved["fingerprint"]);
    let (cert, key) = (
        renewed["cert_pem"].as_str().unwrap().to_owned(),
        renewed["key_pem"].as_str().unwrap().to_owned(),
    );

    // The new leaf's first handshake retires the old one.
    let (status, _, now) = call(
        &site,
        device(&site.paths, &cert, &key),
        "GET",
        "/cert-renewal",
        false,
    )
    .await
    .unwrap();
    assert_eq!((status, now["state"].as_str()), (200, Some("ok")));
    assert_eq!(now["ready"], false);
    assert!(
        call(&site, desk(), "GET", "/health", false).await.is_err(),
        "the old leaf is revoked once the new one is used"
    );
    let (_, _, list) = call(&site, host, "GET", "/remote-auth/owner", true)
        .await
        .unwrap();
    let row = list["certificates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "desk")
        .unwrap()
        .clone();
    assert_eq!(row["state"], "ok");
    assert_eq!(row["fingerprint"], approved["fingerprint"]);
}

#[tokio::test]
async fn hs2_msxyjn_a_read_only_device_may_ask_and_collect_but_not_write() {
    let site = boot().await;
    let host = host(&site.paths);
    let reader = issue_device(&site.paths, "reader").unwrap();
    set_device_role(&site.paths, "host-admin", DeviceRole::ReadWrite).unwrap();
    set_device_role(&site.paths, "reader", DeviceRole::ReadOnly).unwrap();
    let config = || device(&site.paths, &reader.cert_pem, reader.key_pem.expose());
    let (status, _, _) = call(&site, config(), "POST", "/cert-renewal", false)
        .await
        .unwrap();
    assert_eq!(status, 202);
    let (status, _, body) = call(&site, config(), "POST", "/sync/kick", false)
        .await
        .unwrap();
    assert_eq!((status, body["code"].as_str()), (403, Some("read_only")));
    let (status, _, _) = call(
        &site,
        host,
        "POST",
        "/remote-auth/owner/certificates/reader/renew",
        true,
    )
    .await
    .unwrap();
    assert_eq!(status, 200);
    let (status, _, renewed) = call(&site, config(), "POST", "/cert-renewal/fetch", false)
        .await
        .unwrap();
    assert_eq!(status, 200);
    // The renewed leaf keeps the read-only role.
    let renewed_config = device(
        &site.paths,
        renewed["cert_pem"].as_str().unwrap(),
        renewed["key_pem"].as_str().unwrap(),
    );
    let (status, _, body) = call(&site, renewed_config, "POST", "/sync/kick", false)
        .await
        .unwrap();
    assert_eq!((status, body["code"].as_str()), (403, Some("read_only")));
}

#[tokio::test]
async fn hs2_msxyjn_the_host_leaf_renews_without_a_restart() {
    let site = boot().await;
    let host = host(&site.paths);
    let (_, before, _) = call(&site, host.clone(), "GET", "/health", false)
        .await
        .unwrap();
    let (status, _, renewed) = call(
        &site,
        host.clone(),
        "POST",
        "/remote-auth/owner/host-certificate/renew",
        true,
    )
    .await
    .unwrap();
    assert_eq!(status, 200, "{renewed}");
    let (status, after, _) = call(&site, host, "GET", "/health", false).await.unwrap();
    assert_eq!(status, 200, "devices keep working: same CA");
    assert_ne!(after, before);
    assert_eq!(renewed["fingerprint"], after.as_str());
}

/// HS2-9RNVS5: a browser using an OS-installed certificate collects its renewal once as a
/// password-protected `.p12` over its own mTLS connection; importing it and connecting with
/// the new certificate retires the old one.
#[tokio::test]
async fn hs2_9rnvs5_a_browser_collects_its_renewal_once_as_a_p12() {
    use base64::Engine as _;
    let site = boot().await;
    let host = host(&site.paths);
    let old = issue_device(&site.paths, "synthetic-browser").unwrap();
    let other = issue_device(&site.paths, "synthetic-other").unwrap();
    let browser = || device(&site.paths, &old.cert_pem, old.key_pem.expose());
    let path = "/cert-renewal/fetch-p12";

    // Before approval: refused with /fetch's code, and nothing is consumed.
    let (status, _, body) = call(&site, browser(), "POST", path, false).await.unwrap();
    assert_eq!((status, body["code"].as_str()), (409, Some("no_renewal")));
    let (status, _, _) = call(&site, browser(), "GET", path, false).await.unwrap();
    assert_eq!(status, 405);
    let (status, _, _) = call(&site, browser(), "POST", "/cert-renewal", false)
        .await
        .unwrap();
    assert_eq!(status, 202);
    let (status, _, approved) = call(
        &site,
        host.clone(),
        "POST",
        "/remote-auth/owner/certificates/synthetic-browser/renew",
        true,
    )
    .await
    .unwrap();
    assert_eq!(status, 200, "{approved}");

    // Another device collects nothing.
    let stranger = device(&site.paths, &other.cert_pem, other.key_pem.expose());
    let (status, _, body) = call(&site, stranger, "POST", path, false).await.unwrap();
    assert_eq!((status, body["code"].as_str()), (409, Some("no_renewal")));

    let (status, _, head, answer) = exchange(&site, browser(), "POST", path, false)
        .await
        .unwrap();
    assert_eq!(status, 200, "{answer}");
    assert!(head.contains("content-type: application/json"), "{head}");
    assert!(head.contains("cache-control: no-store"), "{head}");
    assert!(head.contains("pragma: no-cache"), "{head}");
    assert!(head.contains("x-content-type-options: nosniff"), "{head}");
    assert_eq!(answer["file_name"], "synthetic-browser-renewal.p12");
    assert_eq!(answer["media_type"], "application/x-pkcs12");
    assert_eq!(answer["friendly_name"], "synthetic-browser");
    assert_eq!(answer["fingerprint"], approved["fingerprint"]);
    assert!(answer.get("key_pem").is_none());
    let passphrase = answer["passphrase"].as_str().unwrap().to_owned();
    let archive = base64::engine::general_purpose::STANDARD
        .decode(answer["p12_base64"].as_str().unwrap())
        .unwrap();
    assert!(p12_keystore::KeyStore::from_pkcs12(&archive, "wrong passphrase").is_err());
    let keystore = p12_keystore::KeyStore::from_pkcs12(&archive, &passphrase).unwrap();
    let (alias, chain) = keystore.private_key_chain().unwrap();
    assert_eq!(alias, "synthetic-browser");
    assert_eq!(
        hotsheet_tls::fingerprint_of_der(chain.chain()[0].as_der()),
        approved["fingerprint"].as_str().unwrap()
    );

    // One-time: a repeat and a PEM fetch are refused; the device learns it collected.
    let (status, _, body) = call(&site, browser(), "POST", path, false).await.unwrap();
    assert_eq!(
        (status, body["code"].as_str()),
        (409, Some("already_collected"))
    );
    let (status, _, body) = call(&site, browser(), "POST", "/cert-renewal/fetch", false)
        .await
        .unwrap();
    assert_eq!(
        (status, body["code"].as_str()),
        (409, Some("already_collected"))
    );
    let (status, _, status_body) = call(&site, browser(), "GET", "/cert-renewal", false)
        .await
        .unwrap();
    assert_eq!(status, 200);
    assert_eq!(status_body["ready"], false);
    assert!(status_body["collected_at"].is_i64());

    // The imported identity's first handshake retires the old certificate.
    let key = chain.key().to_vec();
    let leaf = chain.chain()[0].as_der().to_vec();
    let mut imported = rustls::ClientConfig::builder()
        .with_root_certificates(roots(&site.paths))
        .with_client_auth_cert(
            vec![CertificateDer::from(leaf)],
            PrivateKeyDer::try_from(key).unwrap(),
        )
        .unwrap();
    imported.resumption = rustls::client::Resumption::disabled();
    let (status, _, now) = call(&site, imported, "GET", "/cert-renewal", false)
        .await
        .unwrap();
    assert_eq!((status, now["state"].as_str()), (200, Some("ok")));
    assert!(
        call(&site, browser(), "GET", "/health", false)
            .await
            .is_err(),
        "the old certificate is revoked once the new one is used"
    );
}

/// HS2-9RNVS5: a read-only browser certificate may still collect its `.p12`.
#[tokio::test]
async fn hs2_9rnvs5_a_read_only_browser_may_collect_its_p12() {
    let site = boot().await;
    let host = host(&site.paths);
    let reader = issue_device(&site.paths, "synthetic-reader").unwrap();
    set_device_role(&site.paths, "host-admin", DeviceRole::ReadWrite).unwrap();
    set_device_role(&site.paths, "synthetic-reader", DeviceRole::ReadOnly).unwrap();
    let (status, _, _) = call(
        &site,
        host,
        "POST",
        "/remote-auth/owner/certificates/synthetic-reader/renew",
        true,
    )
    .await
    .unwrap();
    assert_eq!(status, 200);
    let config = device(&site.paths, &reader.cert_pem, reader.key_pem.expose());
    let (status, _, body) = call(&site, config, "POST", "/cert-renewal/fetch-p12", false)
        .await
        .unwrap();
    assert_eq!(status, 200, "{body}");
    assert!(body["passphrase"].is_string());
}

/// HS2-9RNVS5: without a verified device certificate (here, the plain router with the machine
/// secret) the route answers 401 `certificate_required` and records nothing.
#[tokio::test]
async fn hs2_9rnvs5_fetch_p12_requires_a_device_certificate() {
    use tower::ServiceExt as _;
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let paths = Paths::at(dir.path().join("tls"));
    init_ca(&paths, &[]).unwrap();
    issue_device(&paths, "synthetic-browser").unwrap();
    hotsheet_tls::approve_renewal(&paths, "synthetic-browser", 0).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_tls_dir(&paths.dir);
    let response = app(state)
        .oneshot(
            axum::http::Request::post("/cert-renewal/fetch-p12")
                .header("X-Hotsheet-Secret", SECRET)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let body = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["code"], "certificate_required");
    assert!(
        !std::fs::read_to_string(paths.renewals())
            .unwrap()
            .contains("collected_at")
    );
}
