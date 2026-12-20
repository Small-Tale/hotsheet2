//! Tier-1 **mTLS** server config (`docs/04` §4.6, HS2-VT3JMF): a rustls `ServerConfig` that
//! **requires** a client certificate, verifies it chains to the project CA, and rejects any
//! cert whose fingerprint is on the revocation list. The CA + cert material comes from
//! [`hotsheet_tls`]; this module is the server transport half. Certificate issuance
//! stays independent of transport; the CLI's remote adapter supplies client-side rustls.
//!
//! Chain verification is delegated to rustls's own [`WebPkiClientVerifier`] — we do **not**
//! hand-roll certificate-path validation. We only add a revocation gate on top: reject early
//! if the end-entity cert's SHA-256 fingerprint is revoked, else defer to WebPKI.

use std::fs::File;
use std::io::BufReader;
use std::sync::Arc;

use rustls::DistinguishedName;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::WebPkiClientVerifier;
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};

use hotsheet_ticketing::orchestration::transport_paths::is_machine_path;
use hotsheet_tls::Paths;

/// Present only when the TLS handshake verified a device certificate.
#[derive(Clone, Copy)]
pub struct CertificateAuthenticated;

/// HS2-CRBR8X: the verified device certificate's SHA-256 fingerprint (lowercase hex),
/// so a hosting machine's session journal can name the device that asked.
#[derive(Clone)]
pub struct CertificateFingerprint(pub String);

/// Build a mutual-TLS `ServerConfig`: the server presents its leaf, and every client must
/// present a cert that chains to the project CA and isn't revoked. Errors if the store's TLS
/// material isn't initialized (`cert init`).
pub fn build_server_config(paths: &Paths) -> anyhow::Result<rustls::ServerConfig> {
    if !paths.is_initialized() {
        anyhow::bail!("TLS not initialized for this store — run `hotsheet-cli cert init` first");
    }
    // Install a process-default crypto provider once (aws-lc-rs, rustls's default); ignore the
    // error if another part of the process already installed one.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    // The CA is the sole trust root for client certs.
    let mut roots = rustls::RootCertStore::empty();
    for cert in load_certs(&paths.ca_cert())? {
        roots.add(cert)?;
    }
    let webpki = WebPkiClientVerifier::builder(Arc::new(roots))
        .build()
        .map_err(|e| anyhow::anyhow!("client verifier: {e}"))?;
    let verifier = Arc::new(RevocationCheckingVerifier {
        inner: webpki,
        // Hold the file path (not a snapshot) and re-read it per handshake, so `cert revoke`
        // takes effect on the next connection without a server restart (HS2-MPC0QF).
        revoked_file: paths.revoked(),
    });

    let mut config = rustls::ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_cert_resolver(Arc::new(ReloadingServerCert::open(paths)?));
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

/// HS2-MSXYJN: the host leaf, re-read when `cert renew-host` or App Settings replaces it, so
/// a renewal applies on the next handshake without a restart. Each handshake costs two file
/// stats; a pair that fails to load or does not match keeps the last good one.
/// HS2-0BK2SB: every load reads the pair under the material lock, so it never meets a renewal
/// between its key and its leaf.
#[derive(Debug)]
struct ReloadingServerCert {
    dir: std::path::PathBuf,
    cert: std::path::PathBuf,
    key: std::path::PathBuf,
    loaded: std::sync::Mutex<(FileStamps, Arc<rustls::sign::CertifiedKey>)>,
}

type FileStamps = [Option<std::time::SystemTime>; 2];

impl ReloadingServerCert {
    fn open(paths: &Paths) -> anyhow::Result<Self> {
        let (cert, key) = (paths.server_cert(), paths.server_key());
        let stamps = file_stamps(&cert, &key);
        let loaded = certified_key(paths)?;
        Ok(Self {
            dir: paths.dir.clone(),
            cert,
            key,
            loaded: std::sync::Mutex::new((stamps, loaded)),
        })
    }
}

fn file_stamps(cert: &std::path::Path, key: &std::path::Path) -> FileStamps {
    [cert, key].map(|path| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
    })
}

fn certified_key(paths: &Paths) -> anyhow::Result<Arc<rustls::sign::CertifiedKey>> {
    let (certs, key) = server_pair(paths)?;
    let signing = rustls::crypto::aws_lc_rs::sign::any_supported_type(&key)?;
    let certified = rustls::sign::CertifiedKey::new(certs, signing);
    certified.keys_match()?;
    Ok(Arc::new(certified))
}

/// The host leaf chain and its key, read together under the material lock (HS2-0BK2SB).
fn server_pair(
    paths: &Paths,
) -> anyhow::Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let pair = hotsheet_tls::read_server_pair(paths)?;
    let certs =
        rustls_pemfile::certs(&mut pair.cert_pem.as_bytes()).collect::<Result<Vec<_>, _>>()?;
    if certs.is_empty() {
        anyhow::bail!("no certificate in {}", paths.server_cert().display());
    }
    let key = rustls_pemfile::private_key(&mut pair.key_pem.expose().as_bytes())?
        .ok_or_else(|| anyhow::anyhow!("no private key in {}", paths.server_key().display()))?;
    Ok((certs, key))
}

impl rustls::server::ResolvesServerCert for ReloadingServerCert {
    fn resolve(
        &self,
        _hello: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        let mut loaded = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stamps = file_stamps(&self.cert, &self.key);
        if stamps != loaded.0
            && let Ok(next) = certified_key(&Paths::at(&self.dir))
        {
            *loaded = (stamps, next);
        }
        Some(loaded.1.clone())
    }
}

/// TLS with a verified server certificate and application-session client authorization.
/// The same store CA/server leaf is used as mTLS, but clients do not need certificates.
pub fn build_https_server_config(paths: &Paths) -> anyhow::Result<rustls::ServerConfig> {
    if !paths.is_initialized() {
        anyhow::bail!("TLS not initialized for this store — run `hotsheet-cli cert init` first");
    }
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (certs, key) = server_pair(paths)?;
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

/// Serve `app` over mutual TLS on `listener` until `shutdown` resolves (axum 0.8 has no
/// built-in TLS, so this is the manual `tokio-rustls` acceptor + hyper connection loop). On
/// the shutdown signal we stop accepting; in-flight connections finish in their own tasks.
pub async fn serve_tls(
    listener: tokio::net::TcpListener,
    app: axum::Router,
    config: rustls::ServerConfig,
    shutdown: impl std::future::Future<Output = ()> + Send,
) -> anyhow::Result<()> {
    serve_tls_with_acl(listener, app, config, None, shutdown).await
}

/// Serve mTLS with optional per-certificate authorization. When `acl_file` exists, unknown
/// fingerprints are denied and read-only identities may use only safe HTTP methods.
pub async fn serve_tls_with_acl(
    listener: tokio::net::TcpListener,
    app: axum::Router,
    config: rustls::ServerConfig,
    acl_file: Option<std::path::PathBuf>,
    shutdown: impl std::future::Future<Output = ()> + Send,
) -> anyhow::Result<()> {
    use hyper_util::rt::{TokioExecutor, TokioIo};
    use hyper_util::server::conn::auto::Builder;
    use hyper_util::service::TowerToHyperService;
    use tokio_rustls::TlsAcceptor;

    let acceptor = TlsAcceptor::from(Arc::new(config));
    let grants = Arc::new(DeviceGrants::new(acl_file.as_deref()));
    // Track every served connection so a shutdown drains them like axum's plaintext
    // `with_graceful_shutdown` (HS2-W1KJR4); the caller bounds how long that drain may take.
    // Each connection task holds a sender clone; the drain ends when every clone is gone.
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let (live_tx, mut live_rx) = tokio::sync::mpsc::channel::<()>(1);
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, peer)) = accepted else { continue };
                let acceptor = acceptor.clone();
                let app = app.clone();
                let acl_file = acl_file.clone();
                let grants = Arc::clone(&grants);
                let mut stop_rx = stop_rx.clone();
                let live = live_tx.clone();
                tokio::spawn(async move {
                    // A failed TLS handshake (no/for bad client cert) just drops the connection.
                    let Ok(tls) = acceptor.accept(stream).await else { return };
                    let fingerprint = tls
                        .get_ref()
                        .1
                        .peer_certificates()
                        .and_then(|certs| certs.first())
                        .map(|cert| hotsheet_tls::fingerprint_of_der(cert.as_ref()));
                    // HS2-MSXYJN: a renewed device's first handshake with its new leaf retires
                    // the older one. The material lives beside the ACL file.
                    if let (Some(fingerprint), Some(dir)) = (
                        fingerprint.as_deref(),
                        acl_file.as_deref().and_then(std::path::Path::parent),
                    ) && let Err(error) =
                        hotsheet_tls::retire_if_renewed(&Paths::at(dir), fingerprint)
                    {
                        tracing::warn!("could not retire a renewed device certificate: {error}");
                    }
                    // HS2-5EWGT1: the connection carries who it is; its role is read per
                    // request from the shared, change-reloaded ACL and revocation list.
                    let access = CertificateAccess {
                        grants: Arc::clone(&grants),
                        fingerprint: fingerprint.clone(),
                        loopback: peer.ip().is_loopback(),
                    };
                    let app = app
                        .layer(axum::middleware::from_fn(enforce_client_access))
                        .layer(axum::Extension(access))
                        .layer(axum::Extension(axum::extract::ConnectInfo(peer)));
                    let app = if let Some(fingerprint) = fingerprint {
                        app.layer(axum::Extension(CertificateAuthenticated))
                            .layer(axum::Extension(CertificateFingerprint(fingerprint)))
                    } else {
                        app
                    };
                    let io = TokioIo::new(tls);
                    let svc = TowerToHyperService::new(app);
                    let builder = Builder::new(TokioExecutor::new());
                    let connection = builder.serve_connection_with_upgrades(io, svc);
                    let mut connection = std::pin::pin!(connection);
                    tokio::select! {
                        _ = connection.as_mut() => {}
                        () = async { let _ = stop_rx.wait_for(|stop| *stop).await; } => {
                            // Finish the in-flight request, then close (no keep-alive reuse).
                            connection.as_mut().graceful_shutdown();
                            let _ = connection.await;
                        }
                    }
                    drop(live);
                });
            }
            _ = &mut shutdown => break,
        }
    }
    // Stop accepting, ask each open connection to finish its in-flight request, and wait.
    drop(listener);
    let _ = stop_tx.send(true); // the receiver may be gone; nothing to tell
    drop(live_tx);
    let _ = live_rx.recv().await;
    Ok(())
}

/// Run a long-lived `stream` (a change socket or a terminal attach) until it ends, or until the
/// device certificate that opened it may no longer read, or `write` (HS2-KY2BV7). Without a
/// certificate the stream runs as before; a browser session has its own recheck.
pub(crate) async fn until_certificate_ends(
    access: Option<CertificateAccess>,
    write: bool,
    stream: impl std::future::Future<Output = ()>,
) {
    match access.filter(CertificateAccess::certified) {
        Some(access) => {
            tokio::select! {
                () = stream => {}
                () = access.ended(write) => {}
            }
        }
        None => stream.await,
    }
}

/// One file's identity, so a cached parse is reused until the file is replaced or edited.
type FileStamp = Option<(Option<std::time::SystemTime>, u64, u64)>;

fn file_stamp(path: &std::path::Path) -> FileStamp {
    let metadata = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&metadata);
    #[cfg(not(unix))]
    let inode = 0;
    Some((metadata.modified().ok(), metadata.len(), inode))
}

/// A listener's device authorization (HS2-5EWGT1): the ACL and the revocation list beside it,
/// read on each request and re-parsed only when a file changed. A role change or a revocation
/// therefore applies to the next request on an open keep-alive connection, not only to the
/// next connection.
#[derive(Debug)]
pub(crate) struct DeviceGrants {
    acl_file: Option<std::path::PathBuf>,
    revoked_file: Option<std::path::PathBuf>,
    cache: std::sync::Mutex<GrantCache>,
    #[cfg(test)]
    _fixture_dir: Option<tempfile::TempDir>,
}

type AclRead = Result<Option<hotsheet_tls::DeviceAcl>, ()>;

#[derive(Debug, Default)]
struct GrantCache {
    acl: Option<(FileStamp, AclRead)>,
    revoked: Option<(FileStamp, std::collections::HashSet<String>)>,
}

impl DeviceGrants {
    fn new(acl_file: Option<&std::path::Path>) -> Self {
        Self {
            acl_file: acl_file.map(std::path::Path::to_path_buf),
            // The material lives beside the ACL file, as for renewal retirement.
            revoked_file: acl_file
                .and_then(std::path::Path::parent)
                .map(|dir| Paths::at(dir).revoked()),
            cache: std::sync::Mutex::default(),
            #[cfg(test)]
            _fixture_dir: None,
        }
    }

    /// The current role of the certificate with `fingerprint`. A revoked certificate is
    /// denied; without an ACL file every unrevoked CA member reads and writes.
    fn role(&self, fingerprint: Option<&str>) -> hotsheet_tls::DeviceRole {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let (Some(path), Some(fingerprint)) = (self.revoked_file.as_deref(), fingerprint) {
            let stamp = file_stamp(path);
            if cache
                .revoked
                .as_ref()
                .is_none_or(|(seen, _)| *seen != stamp)
            {
                cache.revoked = Some((stamp, hotsheet_tls::load_revoked_file(path)));
            }
            if cache
                .revoked
                .as_ref()
                .is_some_and(|(_, revoked)| revoked.contains(fingerprint))
            {
                return hotsheet_tls::DeviceRole::Deny;
            }
        }
        let Some(path) = self.acl_file.as_deref() else {
            return hotsheet_tls::DeviceRole::ReadWrite;
        };
        let stamp = file_stamp(path);
        if cache.acl.as_ref().is_none_or(|(seen, _)| *seen != stamp) {
            cache.acl = Some((stamp, hotsheet_tls::load_acl_file(path).map_err(|_| ())));
        }
        match cache.acl.as_ref().map(|(_, acl)| acl) {
            Some(Ok(Some(acl))) => fingerprint
                .and_then(|fpr| acl.devices.get(fpr).copied())
                .unwrap_or(hotsheet_tls::DeviceRole::Deny),
            Some(Err(())) => hotsheet_tls::DeviceRole::Deny,
            Some(Ok(None)) | None => hotsheet_tls::DeviceRole::ReadWrite,
        }
    }
}

/// The device certificate a connection presented, and the listener's live authorization
/// (HS2-5EWGT1). Attached to every request on an mTLS connection.
#[derive(Clone, Debug)]
pub(crate) struct CertificateAccess {
    grants: Arc<DeviceGrants>,
    fingerprint: Option<String>,
    loopback: bool,
}

impl CertificateAccess {
    /// The certificate's role now.
    pub(crate) fn role(&self) -> hotsheet_tls::DeviceRole {
        self.grants.role(self.fingerprint.as_deref())
    }

    /// Whether the connection presented a device certificate (an HTTPS listener's connections
    /// carry this access without one).
    pub(crate) fn certified(&self) -> bool {
        self.fingerprint.is_some()
    }

    /// Whether the certificate may still read, or `write` (HS2-KY2BV7).
    pub(crate) fn allows(&self, write: bool) -> bool {
        match self.role() {
            hotsheet_tls::DeviceRole::ReadWrite => true,
            hotsheet_tls::DeviceRole::ReadOnly => !write,
            hotsheet_tls::DeviceRole::Deny => false,
        }
    }

    /// Resolves once the certificate is revoked, retired by a renewal or denied, or (for a
    /// `write` stream) made read-only. Checked every second, as a browser session's stream is
    /// (HS2-KY2BV7); each check costs two file stats while nothing changed.
    pub(crate) async fn ended(&self, write: bool) {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
        loop {
            interval.tick().await;
            if !self.allows(write) {
                return;
            }
        }
    }

    /// An access whose files never change role: `role` stands in for the ACL (tests).
    #[cfg(test)]
    fn fixed(role: hotsheet_tls::DeviceRole, loopback: bool) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("hs2-fixed-acl-")
            .tempdir()
            .unwrap();
        let acl = dir.path().join("acl.json");
        let mut devices = std::collections::BTreeMap::new();
        devices.insert("fixed".to_owned(), role);
        std::fs::write(
            &acl,
            serde_json::to_string(&hotsheet_tls::DeviceAcl { devices }).unwrap(),
        )
        .unwrap();
        let mut grants = DeviceGrants::new(Some(&acl));
        grants._fixture_dir = Some(dir);
        Self {
            grants: Arc::new(grants),
            fingerprint: Some("fixed".to_owned()),
            loopback,
        }
    }
}

async fn enforce_client_access(
    axum::Extension(access): axum::Extension<CertificateAccess>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    // HS2-1Y45MZ: remote enrollment manages this machine's secrets; mounted peers
    // may discover its identity/checkouts, but cannot administer its other bindings.
    if !access.loopback
        && (request.uri().path() == "/remotes"
            || request.uri().path().starts_with("/remotes/")
            || is_machine_path(request.uri().path())
            || request
                .extensions()
                .get::<axum::extract::MatchedPath>()
                .is_some_and(|path| is_machine_path(path.as_str())))
    {
        return (
            axum::http::StatusCode::FORBIDDEN,
            "remote registry administration requires a loopback connection",
        )
            .into_response();
    }
    let safe = read_only_request_allowed(request.method(), request.uri().path());
    match access.role() {
        hotsheet_tls::DeviceRole::ReadWrite => next.run(request).await,
        hotsheet_tls::DeviceRole::ReadOnly if safe => next.run(request).await,
        hotsheet_tls::DeviceRole::ReadOnly => {
            // HS2-EBHDSB: discard a small request body before refusing. Answering while
            // the client is still sending resets the connection, and the client then
            // reports a transport failure instead of this refusal. Bounded, so a
            // read-only device cannot make the server read more than this.
            let _ = axum::body::to_bytes(request.into_body(), READ_ONLY_REFUSAL_DRAIN).await;
            // HS2-AW2AKF: a stable code, so a peer's orchestrator reports a read-only pairing
            // as such instead of a provider credential failure.
            crate::api_error::ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                "client certificate is read-only",
            )
            .with_code("read_only")
            .into_response()
        }
        hotsheet_tls::DeviceRole::Deny => crate::api_error::ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "client certificate is not authorized",
        )
        .with_code("certificate_denied")
        .into_response(),
    }
}

/// Most of a refused JSON request; anything longer is not worth reading to refuse.
const READ_ONLY_REFUSAL_DRAIN: usize = 64 * 1024;

fn read_only_request_allowed(method: &axum::http::Method, path: &str) -> bool {
    // HS2-MSXYJN: a read-only device still asks for, and collects, its own renewal, also as a
    // one-time `.p12` (HS2-9RNVS5).
    if *method == axum::http::Method::POST
        && matches!(
            path,
            "/cert-renewal" | "/cert-renewal/fetch" | "/cert-renewal/fetch-p12"
        )
    {
        return true;
    }
    matches!(
        *method,
        axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
    ) && !(path.starts_with("/terminals/") && path.ends_with("/attach"))
}

/// Wraps rustls's WebPKI client verifier with a revocation check. Chain validation is the
/// inner verifier's job; we reject a revoked end-entity fingerprint before delegating. The
/// revocation list is re-read from disk on each handshake so a revoke applies live.
#[derive(Debug)]
struct RevocationCheckingVerifier {
    inner: Arc<dyn ClientCertVerifier>,
    revoked_file: std::path::PathBuf,
}

impl ClientCertVerifier for RevocationCheckingVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        self.inner.root_hint_subjects()
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        // Cheap reject first: a revoked device never gets in, even with a valid chain. The
        // list is re-read per handshake (handshakes are infrequent), so `cert revoke` is live.
        let fpr = hotsheet_tls::fingerprint_of_der(end_entity.as_ref());
        if hotsheet_tls::load_revoked_file(&self.revoked_file).contains(&fpr) {
            return Err(rustls::Error::General(
                "client certificate has been revoked".into(),
            ));
        }
        self.inner
            .verify_client_cert(end_entity, intermediates, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn load_certs(path: &std::path::Path) -> anyhow::Result<Vec<CertificateDer<'static>>> {
    let mut reader = BufReader::new(File::open(path)?);
    let certs = rustls_pemfile::certs(&mut reader).collect::<Result<Vec<_>, _>>()?;
    if certs.is_empty() {
        anyhow::bail!("no certificate in {}", path.display());
    }
    Ok(certs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_tls::{init_ca, issue_device, revoke_device};

    #[test]
    fn hs2_e3xamg_fixed_acl_is_removed_after_the_last_access_drops() {
        let access = CertificateAccess::fixed(hotsheet_tls::DeviceRole::ReadOnly, true);
        let acl = access.grants.acl_file.as_ref().unwrap().clone();
        let directory = acl.parent().unwrap();
        let cloned_access = access.clone();

        assert!(acl.is_file());
        drop(access);
        assert!(acl.is_file());
        assert_eq!(cloned_access.role(), hotsheet_tls::DeviceRole::ReadOnly);

        drop(cloned_access);
        let exists_after_drop = directory.exists();
        if exists_after_drop {
            std::fs::remove_dir_all(directory).unwrap();
        }
        assert!(!exists_after_drop);
    }

    #[tokio::test]
    async fn hs2_1y45mz_off_box_registry_administration_is_denied_even_for_a_writer() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;
        for (loopback, role, method, expected) in [
            (
                false,
                hotsheet_tls::DeviceRole::ReadWrite,
                "GET",
                StatusCode::FORBIDDEN,
            ),
            (
                false,
                hotsheet_tls::DeviceRole::ReadOnly,
                "GET",
                StatusCode::FORBIDDEN,
            ),
            (
                true,
                hotsheet_tls::DeviceRole::ReadOnly,
                "POST",
                StatusCode::FORBIDDEN,
            ),
            (
                true,
                hotsheet_tls::DeviceRole::ReadWrite,
                "GET",
                StatusCode::OK,
            ),
        ] {
            let router = axum::Router::new()
                .route(
                    "/remotes",
                    axum::routing::get(|| async { StatusCode::OK })
                        .post(|| async { StatusCode::OK }),
                )
                .layer(axum::middleware::from_fn(enforce_client_access))
                .layer(axum::Extension(CertificateAccess::fixed(role, loopback)));
            let response = router
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/remotes")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
    }

    #[tokio::test]
    async fn hs2_4j6v46_binding_resolve_and_inspect_are_serving_machine_local_for_every_role() {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use tower::ServiceExt;
        for path in [
            "/checkouts/owner/orchestration/targets/id/binding",
            "/checkouts/owner/orchestration/targets/id/resolve",
            "/checkouts/owner/orchestration/inspect",
            // HS2-SBQ3T8: the access check and the journal never leave the machine.
            "/checkouts/owner/orchestration/targets/id/access",
            "/checkouts/owner/orchestration/audit",
            // HS2-CRBR8X: so is the journal of the sessions this machine hosted.
            "/checkouts/owner/orchestration/hosted-audit",
            // HS2-YCJDEB: a dry run reads this machine's bindings and rules.
            "/checkouts/owner/orchestration/policy/dry-run",
            // HS2-XHQ1EH: permission requests and remembered rules are this machine's.
            "/checkouts/owner/orchestration/permissions",
            "/checkouts/owner/orchestration/permissions/id",
            "/checkouts/owner/orchestration/permission-rules",
            "/checkouts/owner/orchestration/permission-rules/id",
            // HS2-JWV5S1: and so are the retired files.
            "/checkouts/owner/orchestration/retired-permissions",
            // HS2-ZCR3Y7: kept step output never leaves the machine.
            "/checkouts/owner/target-validation-output/0000000000000000000000000000000000000000000000000000000000000000",
            // HS2-AZ15GA: orchestrating uses this machine's gate.
            "/checkouts/owner/orchestration/tickets/create",
            "/checkouts/owner/orchestration/tickets/links",
            // HS2-EBHDSB: run records are this machine's.
            "/checkouts/owner/orchestration/runs",
            "/checkouts/owner/orchestration/runs/id",
            "/checkouts/owner/orchestration/runs/id/sync",
            "/checkouts/owner/orchestration/run-events",
            // HS2-5JBYPV: gate records and deployment requests are this machine's.
            "/checkouts/owner/orchestration/runs/id/gates",
            "/checkouts/owner/orchestration/runs/id/gate-sync",
            "/checkouts/owner/orchestration/runs/id/deployments",
            // HS2-GD3NNK: review marks are this machine's records.
            "/checkouts/owner/orchestration/runs/id/reviews",
            "/checkouts/owner/orchestration/gates",
            "/checkouts/owner/orchestration/gates/id",
            // HS2-WBREDM: reconciliation and run control act on this machine's records.
            "/checkouts/owner/orchestration/run-reconcile",
            "/checkouts/owner/orchestration/runs/id/reconcile",
            "/checkouts/owner/orchestration/runs/id/pause",
            "/checkouts/owner/orchestration/runs/id/resume",
            "/checkouts/owner/orchestration/runs/id/handoff",
            "/checkouts/owner/orchestration/runs/id/correct",
            // HS2-S13719: the summary is computed from this machine's records.
            "/checkouts/owner/orchestration/summary",
            // HS2-J89JC7: the timeline is computed from this machine's records.
            "/checkouts/owner/orchestration/timeline",
            // HS2-S3FKJ7: target lines are computed from this machine's records.
            "/checkouts/owner/orchestration/target-lines",
            // HS2-3D8D6V: and so are a remote checkout's lines.
            "/remotes/id/checkouts/checkout/orchestration/target-lines",
            // HS2-SW03MK: a remote's machine read and this machine's paired session there
            // ride this machine's binding credentials.
            "/remotes/id/machine",
            "/remotes/id/session",
            "/remotes/id/renew",
            // HS2-KB2Y51: a push pass uses this machine's bindings and credentials.
            "/checkouts/owner/orchestration/target-lines/push",
            // HS2-AHG7HW: observed tool capacity is this machine's.
            "/checkouts/owner/orchestration/tool-capacity",
            "/checkouts/owner/orchestration/tool-capacity/signals",
            "/checkouts/owner/orchestration/tool-capacity/select",
            // HS2-J8PRTV: asking a target's machine passes this machine's gate.
            "/checkouts/owner/orchestration/targets/id/capacity",
            "/checkouts/owner/orchestration/targets/id/admission",
            // HS2-WN0MXZ: steps, results and the run gate are this machine's.
            "/checkouts/owner/orchestration/validations/define",
            "/checkouts/owner/orchestration/validations/run",
            "/checkouts/owner/orchestration/validations/remove",
            "/checkouts/owner/orchestration/validations/evidence",
            // HS2-42TARA: the plan and the records it is computed from are this machine's.
            "/checkouts/owner/orchestration/readiness/define",
            "/checkouts/owner/orchestration/readiness/show",
            "/checkouts/owner/orchestration/readiness/plan",
            "/checkouts/owner/orchestration/readiness/ready",
            "/checkouts/owner/orchestration/readiness/refresh",
            "/checkouts/owner/orchestration/readiness/remove",
            // HS2-YDY5HJ: moving this machine's plan into the checked-in one.
            "/checkouts/owner/orchestration/readiness/migrate",
            // HS2-JSF985: the provisional ledger is this machine's too.
            "/checkouts/owner/orchestration/readiness/speculation",
            "/checkouts/owner/orchestration/readiness/reopen",
            // HS2-GDJXGZ: session records, starts and stops pass this machine's gate.
            "/checkouts/owner/orchestration/sessions",
            "/checkouts/owner/orchestration/sessions/id",
            "/checkouts/owner/orchestration/sessions/id/sync",
            "/checkouts/owner/orchestration/sessions/id/safe-point",
            "/checkouts/owner/orchestration/sessions/id/stop",
            "/checkouts/owner/orchestration/sessions/id/takeover",
            // HS2-KR28FS: a person hands a session back through this machine's gate.
            "/checkouts/owner/orchestration/sessions/id/hand-back",
            // HS2-R7QH35: telling a session its ticket passes this machine's gate.
            "/checkouts/owner/orchestration/sessions/id/request",
            "/checkouts/owner/orchestration/session-sync",
            // HS2-ECWG50: scheduling reads and acts on this machine's records.
            "/checkouts/owner/orchestration/scheduler/plan",
            "/checkouts/owner/orchestration/scheduler/explain",
            "/checkouts/owner/orchestration/scheduler/decisions",
            "/checkouts/owner/orchestration/scheduler/tick",
            // HS2-HCW7MD: the planner runs on this machine.
            "/checkouts/owner/orchestration/planning/propose",
            "/checkouts/owner/orchestration/planning/show",
            // HS2-190RDX: Update Plan drafts and swaps on this machine.
            "/checkouts/owner/orchestration/planning/update",
            "/checkouts/owner/orchestration/planning/update_finish",
            "/checkouts/owner/orchestration/planning/update_cancel",
            // HS2-A4RVYA: templates and their applies are this machine's.
            "/checkouts/owner/orchestration/templates/list",
            "/checkouts/owner/orchestration/templates/apply",
            // HS2-KXKA7X: triggers live on this machine.
            "/checkouts/owner/orchestration/triggers/list",
            "/checkouts/owner/orchestration/triggers/on",
            // HS2-W27N1D: adding binds here and removing unbinds here.
            "/checkouts/owner/orchestration/projects",
            "/checkouts/owner/orchestration/projects/id",
        ] {
            for role in [
                hotsheet_tls::DeviceRole::ReadWrite,
                hotsheet_tls::DeviceRole::ReadOnly,
                hotsheet_tls::DeviceRole::Deny,
            ] {
                let router = axum::Router::new()
                    .route(
                        path,
                        axum::routing::get(|| async { StatusCode::OK })
                            .post(|| async { StatusCode::OK })
                            .put(|| async { StatusCode::OK })
                            .delete(|| async { StatusCode::OK }),
                    )
                    .layer(axum::middleware::from_fn(enforce_client_access))
                    .layer(axum::Extension(CertificateAccess::fixed(role, false)));
                for method in ["GET", "POST", "PUT", "DELETE"] {
                    assert_eq!(
                        router
                            .clone()
                            .oneshot(
                                Request::builder()
                                    .method(method)
                                    .uri(path)
                                    .body(Body::empty())
                                    .unwrap()
                            )
                            .await
                            .unwrap()
                            .status(),
                        StatusCode::FORBIDDEN
                    );
                }
            }
        }
        let metadata = "/checkouts/owner/orchestration/targets";
        let router = axum::Router::new()
            .route(
                metadata,
                axum::routing::get(|| async { StatusCode::OK }).post(|| async { StatusCode::OK }),
            )
            .layer(axum::middleware::from_fn(enforce_client_access))
            .layer(axum::Extension(CertificateAccess::fixed(
                hotsheet_tls::DeviceRole::ReadOnly,
                false,
            )));
        assert_eq!(
            router
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(metadata)
                        .body(Body::empty())
                        .unwrap()
                )
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            router
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(metadata)
                        .body(Body::empty())
                        .unwrap()
                )
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        // HS2-92FJXM: a client on another machine may list and add this server's open
        // checkouts with the read-write role; read-only lists only, deny nothing.
        let hosted = "/checkouts/owner/orchestration/hosted-projects";
        assert!(!is_machine_path(hosted));
        assert!(!is_machine_path(&format!("{hosted}/target")));
        for (role, get, post) in [
            (
                hotsheet_tls::DeviceRole::ReadWrite,
                StatusCode::OK,
                StatusCode::OK,
            ),
            (
                hotsheet_tls::DeviceRole::ReadOnly,
                StatusCode::OK,
                StatusCode::FORBIDDEN,
            ),
            (
                hotsheet_tls::DeviceRole::Deny,
                StatusCode::FORBIDDEN,
                StatusCode::FORBIDDEN,
            ),
        ] {
            let router = axum::Router::new()
                .route(
                    hosted,
                    axum::routing::get(|| async { StatusCode::OK })
                        .post(|| async { StatusCode::OK }),
                )
                .route(
                    "/checkouts/owner/orchestration/hosted-projects/{target}",
                    axum::routing::delete(|| async { StatusCode::OK }),
                )
                .layer(axum::middleware::from_fn(enforce_client_access))
                .layer(axum::Extension(CertificateAccess::fixed(role, false)));
            for (method, path, expected) in [
                ("GET", hosted.to_owned(), get),
                ("POST", hosted.to_owned(), post),
                // HS2-0G80WD: removing from another machine is fenced like adding.
                ("DELETE", format!("{hosted}/target"), post),
            ] {
                assert_eq!(
                    router
                        .clone()
                        .oneshot(
                            Request::builder()
                                .method(method)
                                .uri(&path)
                                .body(Body::empty())
                                .unwrap()
                        )
                        .await
                        .unwrap()
                        .status(),
                    expected,
                    "{role:?} {method}"
                );
            }
        }
    }

    /// Decode the first certificate in a PEM to DER (test/verify helper).
    fn pem_first_der(pem: &str) -> CertificateDer<'static> {
        let mut reader = std::io::BufReader::new(pem.as_bytes());
        rustls_pemfile::certs(&mut reader).next().unwrap().unwrap()
    }

    /// Build a verifier over a fresh CA and exercise accept / reject-foreign / reject-revoked
    /// at the verifier layer (the security-critical decision), without a live socket.
    #[test]
    fn verifier_accepts_a_ca_signed_cert_rejects_foreign_and_revoked() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path().join("tls"));
        init_ca(&paths, &[]).unwrap();
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        // Rebuild just the verifier (not the whole ServerConfig, which needs a live handshake).
        let mut roots = rustls::RootCertStore::empty();
        for c in load_certs(&paths.ca_cert()).unwrap() {
            roots.add(c).unwrap();
        }
        let webpki = WebPkiClientVerifier::builder(Arc::new(roots))
            .build()
            .unwrap();
        let now = UnixTime::now();

        // A device cert this CA issued verifies.
        let good = issue_device(&paths, "laptop").unwrap();
        let good_der = pem_first_der(&good.cert_pem);
        // One verifier over the live revoked-file path — reused across the revoke to prove
        // hot-reload (HS2-MPC0QF): no rebuild between the accept and the reject.
        let verifier = RevocationCheckingVerifier {
            inner: webpki,
            revoked_file: paths.revoked(),
        };
        assert!(
            verifier.verify_client_cert(&good_der, &[], now).is_ok(),
            "a CA-signed device cert should verify"
        );

        // A cert from a DIFFERENT CA is rejected (chain failure via the inner verifier).
        let other_home = tempfile::tempdir().unwrap();
        let other = Paths::at(other_home.path().join("tls"));
        init_ca(&other, &[]).unwrap();
        let foreign = issue_device(&other, "laptop").unwrap();
        let foreign_der = pem_first_der(&foreign.cert_pem);
        assert!(
            verifier.verify_client_cert(&foreign_der, &[], now).is_err(),
            "a cert from an unrelated CA must be rejected"
        );

        // Revoking the good device makes its (still CA-valid) cert fail on the SAME verifier —
        // it re-reads the revocation file per check, no restart/rebuild.
        revoke_device(&paths, "laptop").unwrap();
        assert!(
            verifier.verify_client_cert(&good_der, &[], now).is_err(),
            "a revoked cert must be rejected live, without rebuilding the verifier"
        );
    }

    #[test]
    fn read_only_http_excludes_bidirectional_terminal_attach() {
        assert!(read_only_request_allowed(
            &axum::http::Method::GET,
            "/tickets"
        ));
        assert!(!read_only_request_allowed(
            &axum::http::Method::POST,
            "/tickets"
        ));
        assert!(!read_only_request_allowed(
            &axum::http::Method::GET,
            "/terminals/t1/attach"
        ));
    }
}
