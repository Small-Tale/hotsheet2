//! HS2-KQ8NEP: actual server-only HTTPS redemption through the owner-managed listener.

use std::io::BufReader;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use hotsheet_tls::{DeviceRole, Paths};
use http_body_util::BodyExt;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;
use tower::ServiceExt;

const SECRET: &str = "synthetic-owner-secret";
const ENROLLMENT: &str = "/remote-auth/owner/enrollment";

struct Site {
    _dir: tempfile::TempDir,
    paths: Paths,
    state: AppState,
    router: axum::Router,
}

fn fixture() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let paths = Paths::at(dir.path().join("tls"));
    hotsheet_tls::init_ca(&paths, &[]).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_remote_auth(dir.path().join("remote-auth.json"))
        .unwrap()
        .with_tls_dir(&paths.dir);
    let router = app(state.clone());
    Site {
        _dir: dir,
        paths,
        state,
        router,
    }
}

async fn owner(
    site: &Site,
    method: &str,
    path: &str,
    body: Option<Value>,
    trusted: bool,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if trusted {
        request = request.header("x-hotsheet-secret", SECRET);
    }
    let response = site
        .router
        .clone()
        .oneshot(
            request
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    if status == StatusCode::CREATED && path == ENROLLMENT {
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    }
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

fn request(name: &str, ttl_seconds: u64) -> Value {
    json!({"name":name,"role":"read_only","ttl_seconds":ttl_seconds,"host":"127.0.0.1"})
}

async fn start(site: &Site, name: &str, ttl: u64) -> Value {
    let (status, result) = owner(site, "POST", ENROLLMENT, Some(request(name, ttl)), true).await;
    assert_eq!(status, StatusCode::CREATED);
    result
}

fn url_parts(enrollment: &Value) -> (&str, &str, &str) {
    let url = enrollment["url"].as_str().unwrap();
    let (url, fingerprint) = url.split_once("#ca-sha256=").unwrap();
    let (address, path) = url
        .strip_prefix("https://")
        .unwrap()
        .split_once('/')
        .unwrap();
    (address, path, fingerprint)
}

fn roots(paths: &Paths) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    let mut pem = BufReader::new(std::fs::File::open(paths.ca_cert()).unwrap());
    for cert in rustls_pemfile::certs(&mut pem) {
        roots.add(cert.unwrap()).unwrap();
    }
    roots
}

/// The phone trusts only the disposable CA, and presents no client certificate.
fn connector(paths: &Paths) -> TlsConnector {
    TlsConnector::from(Arc::new(
        ClientConfig::builder()
            .with_root_certificates(roots(paths))
            .with_no_client_auth(),
    ))
}

struct Download {
    status: u16,
    head: String,
    data: Vec<u8>,
}

async fn exchange(
    site: &Site,
    address: &str,
    method: &str,
    path: &str,
) -> anyhow::Result<Download> {
    exchange_with_identity(site, address, method, path, connector(&site.paths)).await
}

async fn exchange_with_identity(
    site: &Site,
    address: &str,
    method: &str,
    path: &str,
    identity: TlsConnector,
) -> anyhow::Result<Download> {
    tokio::time::timeout(Duration::from_secs(5), async {
        let tcp = TcpStream::connect(address).await?;
        let mut tls = identity.connect(ServerName::try_from("127.0.0.1").unwrap(), tcp).await?;
        let fingerprint = hotsheet_tls::fingerprint_of_der(tls.get_ref().1.peer_certificates().unwrap()[0].as_ref());
        let leaf = hotsheet_tls::host_certificate(&site.paths, time::OffsetDateTime::now_utc().unix_timestamp())?.unwrap();
        assert_eq!(fingerprint, leaf.fingerprint);
        let raw = format!("{method} /{path} HTTP/1.1\r\nHost: {address}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        tls.write_all(raw.as_bytes()).await?;
        let mut buffer = Vec::new();
        tls.read_to_end(&mut buffer).await?;
        let offset = buffer.windows(4).position(|bytes| bytes == b"\r\n\r\n").ok_or_else(|| anyhow::anyhow!("no HTTP response"))?;
        let head = String::from_utf8_lossy(&buffer[..offset]).to_ascii_lowercase();
        let status = head.split_whitespace().nth(1).unwrap().parse()?;
        Ok(Download { status, head, data: buffer[offset + 4..].to_vec() })
    }).await?
}

#[tokio::test]
async fn hs2_kq8nep_one_time_tls_enrollment_preserves_roles_and_rejects_replays() {
    let site = fixture();
    let legacy = hotsheet_tls::issue_device(&site.paths, "existing").unwrap();
    let (status, _) = owner(&site, "POST", ENROLLMENT, Some(request("phone", 60)), false).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for body in [
        json!({"name":"phone","role":"deny","ttl_seconds":60}),
        request("../invalid", 60),
        request("phone", 0),
        request("phone", 601),
        json!({"name":"phone","role":"read_only","ttl_seconds":60,"host":"synthetic.invalid"}),
    ] {
        let (status, _) = owner(&site, "POST", ENROLLMENT, Some(body), true).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let enrollment = start(&site, "phone", 60).await;
    let (address, path, fingerprint) = url_parts(&enrollment);
    assert_eq!(
        fingerprint,
        hotsheet_tls::enrollment::ca_fingerprint(&site.paths).unwrap()
    );
    assert_eq!(enrollment["ca_fingerprint"], fingerprint);
    assert!(hotsheet_tls::enrollment::check_name(&site.paths, "phone").is_ok());
    let (status, list) = owner(&site, "GET", "/remote-auth/owner", None, true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["enrollment"]["phase"], "ready");
    assert_eq!(list["enrollment_epoch"], enrollment["epoch"]);
    assert!(list["revision"].as_u64().unwrap() >= enrollment["revision"].as_u64().unwrap());
    assert!(list["enrollment"].get("url").is_none());
    assert!(list["enrollment"].get("passphrase").is_none());
    assert_eq!(list["enrollment_hosts"], json!(["localhost", "127.0.0.1"]));
    let (status, _) = owner(
        &site,
        "POST",
        ENROLLMENT,
        Some(request("another", 60)),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        exchange(&site, address, "GET", "health")
            .await
            .unwrap()
            .status,
        404
    );
    assert_eq!(
        exchange(&site, address, "GET", "enroll/synthetic-wrong")
            .await
            .unwrap()
            .status,
        404
    );
    assert_eq!(
        exchange(&site, address, "HEAD", path).await.unwrap().status,
        405
    );
    assert_eq!(
        exchange(&site, address, "POST", path).await.unwrap().status,
        405
    );
    assert!(hotsheet_tls::enrollment::check_name(&site.paths, "phone").is_ok());
    // Two actual connections racing valid GETs receive at most one package.
    let (first, second) = tokio::join!(
        exchange(&site, address, "GET", path),
        exchange(&site, address, "GET", path)
    );
    let mut packages = [first, second]
        .into_iter()
        .filter_map(Result::ok)
        .filter(|download| download.status == 200);
    let package = packages.next().expect("one redemption succeeds");
    assert!(packages.next().is_none());
    assert!(package.head.contains("cache-control: no-store"));
    assert!(package.head.contains("content-type: application/x-pkcs12"));
    assert!(package.head.contains("filename=\"phone.p12\""));
    let store = p12_keystore::KeyStore::from_pkcs12(
        &package.data,
        enrollment["passphrase"].as_str().unwrap(),
    )
    .unwrap();
    let (alias, chain) = store.private_key_chain().unwrap();
    assert_eq!(alias, "phone");
    let issued = hotsheet_tls::fingerprint_of_der(chain.chain()[0].as_der());
    let acl = hotsheet_tls::load_acl(&site.paths).unwrap().unwrap();
    assert_eq!(acl.devices[&issued], DeviceRole::ReadOnly);
    assert_eq!(acl.devices[&legacy.fingerprint], DeviceRole::ReadWrite);
    assert!(
        !exchange(&site, address, "GET", path)
            .await
            .is_ok_and(|download| download.status == 200)
    );
    // Import the downloaded key and certificate into a real mTLS client. The main listener
    // still rejects certificate-less handshakes, and its normal per-request ACL reads the
    // new explicit read-only grant. The enrollment listener never modifies this configuration.
    let identity = TlsConnector::from(Arc::new(
        ClientConfig::builder()
            .with_root_certificates(roots(&site.paths))
            .with_client_auth_cert(
                chain
                    .chain()
                    .iter()
                    .map(|cert| CertificateDer::from(cert.as_der().to_vec()))
                    .collect(),
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(chain.key().to_vec())),
            )
            .unwrap(),
    ));
    let main = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let main_address = main.local_addr().unwrap().to_string();
    let config = hotsheet_server::tls::build_server_config(&site.paths).unwrap();
    let main_router = app(site.state.clone().with_remote_listener());
    let acl_path = site.paths.acl();
    let (shutdown, stopped) = tokio::sync::oneshot::channel::<()>();
    let main_task = tokio::spawn(async move {
        hotsheet_server::tls::serve_tls_with_acl(main, main_router, config, Some(acl_path), async {
            let _ = stopped.await;
        })
        .await
    });
    assert!(
        exchange(&site, &main_address, "GET", "cert-renewal")
            .await
            .is_err()
    );
    assert_eq!(
        exchange_with_identity(
            &site,
            &main_address,
            "GET",
            "cert-renewal",
            identity.clone()
        )
        .await
        .unwrap()
        .status,
        200
    );
    assert_eq!(
        exchange_with_identity(&site, &main_address, "POST", "tickets", identity)
            .await
            .unwrap()
            .status,
        403
    );
    shutdown.send(()).unwrap();
    main_task.await.unwrap().unwrap();
    let (_, list) = owner(&site, "GET", "/remote-auth/owner", None, true).await;
    assert_eq!(list["enrollment"]["phase"], "downloaded");
    assert!(
        !list
            .to_string()
            .contains(enrollment["passphrase"].as_str().unwrap())
    );
    let (status, _) = owner(&site, "POST", ENROLLMENT, Some(request("phone", 60)), true).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn hs2_kq8nep_cancel_expiry_and_shutdown_leave_no_issued_certificate() {
    let site = fixture();
    let first = start(&site, "cancelled", 60).await;
    let (address, path, _) = url_parts(&first);
    let cancel = format!("{ENROLLMENT}/{}", first["id"].as_str().unwrap());
    assert_eq!(
        owner(&site, "DELETE", &cancel, None, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    for _ in 0..2 {
        assert_eq!(
            owner(&site, "DELETE", &cancel, None, true).await.0,
            StatusCode::NO_CONTENT
        );
    }
    assert!(
        !exchange(&site, address, "GET", path)
            .await
            .is_ok_and(|download| download.status == 200)
    );
    assert!(hotsheet_tls::enrollment::check_name(&site.paths, "cancelled").is_ok());
    let (_, list) = owner(&site, "GET", "/remote-auth/owner", None, true).await;
    assert_eq!(list["enrollment"]["phase"], "cancelled");
    let second = start(&site, "expired", 1).await;
    let (_, list) = owner(&site, "GET", "/remote-auth/owner", None, true).await;
    assert_eq!(list["enrollment_history"][0]["id"], first["id"]);
    assert_eq!(list["enrollment_history"][0]["phase"], "cancelled");
    assert!(list["enrollment_history"][0].get("url").is_none());
    assert!(list["enrollment_history"][0].get("passphrase").is_none());
    let cursor = list["revision"].as_u64().unwrap();
    let (_, changed) = tokio::time::timeout(
        Duration::from_secs(5),
        owner(
            &site,
            "GET",
            &format!("/remote-auth/owner/changes?after={cursor}"),
            None,
            true,
        ),
    )
    .await
    .unwrap();
    assert_eq!(changed["enrollment"]["phase"], "expired");
    let (address, path, _) = url_parts(&second);
    assert!(
        !exchange(&site, address, "GET", path)
            .await
            .is_ok_and(|download| download.status == 200)
    );
    assert!(hotsheet_tls::enrollment::check_name(&site.paths, "expired").is_ok());
    let third = start(&site, "shutdown", 60).await;
    site.state.begin_stopping();
    let (address, path, _) = url_parts(&third);
    assert!(
        !exchange(&site, address, "GET", path)
            .await
            .is_ok_and(|download| download.status == 200)
    );
    assert!(hotsheet_tls::enrollment::check_name(&site.paths, "shutdown").is_ok());
    assert!(hotsheet_tls::load_acl(&site.paths).unwrap().is_none());
}
