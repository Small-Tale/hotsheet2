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
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or_default();
    // Chunked bodies: keep the JSON object between the first `{` and the last `}`.
    let json = match (body.find('{'), body.rfind('}')) {
        (Some(start), Some(end)) => serde_json::from_str(&body[start..=end]).unwrap_or(Value::Null),
        _ => Value::Null,
    };
    Ok((status, server, json))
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
