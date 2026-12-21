//! HS2-KQ8NEP: a short-lived, server-only HTTPS listener for initial device enrollment.
//! It has no application routes or authentication fallback, and never enters the main router.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json, Router};
use base64::Engine;
use hotsheet_sync::secret::SecretString;
use hotsheet_tls::{DeviceRole, Paths, TlsError};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;

use crate::{AppState, api_error::ApiError};

const MAX_TTL_SECONDS: u64 = 600;
const MAX_CONNECTIONS: usize = 16;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Ready,
    Redeeming,
    Downloaded,
    Expired,
    Cancelled,
    Failed,
}

impl Phase {
    fn active(self) -> bool {
        matches!(self, Self::Ready | Self::Redeeming)
    }
}

/// The manager's cursor-backed snapshot contains no URL or passphrase.
#[derive(Clone, Serialize)]
pub(crate) struct View {
    id: ulid::Ulid,
    name: String,
    role: DeviceRole,
    host: String,
    expires_at: i64,
    phase: Phase,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartRequest {
    name: String,
    role: DeviceRole,
    ttl_seconds: u64,
    host: Option<String>,
}

#[derive(Serialize)]
struct Started {
    #[serde(flatten)]
    view: View,
    url: SecretString,
    passphrase: SecretString,
    ca_fingerprint: String,
    epoch: ulid::Ulid,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<u64>,
}

struct Pending {
    digest: [u8; 32],
    passphrase: SecretString,
}

struct SessionState {
    phase: Phase,
    pending: Option<Pending>,
}

struct Session {
    view: View,
    deadline: Instant,
    paths: Paths,
    state: Mutex<SessionState>,
    stop: watch::Sender<bool>,
}

/// Keep a bounded, secret-free terminal history for cursored lists that coalesce several
/// enrollments. A matching name is insufficient provenance for retaining a passphrase.
const RECENT_ENROLLMENTS: usize = 8;

#[derive(Default)]
struct ManagerState {
    current: Option<Arc<Session>>,
    recent: std::collections::VecDeque<View>,
}

#[derive(Default)]
pub(crate) struct Manager {
    state: Mutex<ManagerState>,
}

impl Manager {
    pub(crate) fn snapshot(&self) -> (Option<View>, Vec<View>) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            state.current.as_ref().map(|session| session.snapshot()),
            state.recent.iter().cloned().collect(),
        )
    }

    fn install(&self, session: Arc<Session>) -> Result<(), ApiError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(previous) = state.current.as_ref().map(|session| session.snapshot()) {
            if previous.phase.active() {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "a device enrollment is already active; cancel it or wait for it to finish",
                )
                .with_code("enrollment_active"));
            }
            state.recent.push_front(previous);
            state.recent.truncate(RECENT_ENROLLMENTS);
        }
        state.current = Some(session);
        Ok(())
    }

    fn cancel(&self, id: ulid::Ulid) -> bool {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state
            .current
            .as_ref()
            .is_some_and(|session| session.view.id == id && session.end_pending(Phase::Cancelled))
    }
}

impl Session {
    fn snapshot(&self) -> View {
        let mut view = self.view.clone();
        view.phase = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .phase;
        view
    }

    /// Expiry, cancellation and redemption compete for the same single pending capability.
    fn end_pending(&self, phase: Phase) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.pending.take().is_none() {
            return false;
        }
        state.phase = phase;
        self.stop.send_replace(true);
        true
    }

    fn redeem(&self, token: &str) -> Option<Pending> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if Instant::now() >= self.deadline {
            return None;
        }
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        // Compare fixed-length hashes, so neither the token nor its prefix is compared.
        if state.pending.as_ref()?.digest != digest {
            return None;
        }
        let pending = state.pending.take();
        state.phase = Phase::Redeeming;
        self.stop.send_replace(true);
        pending
    }

    fn finish_redemption(&self, phase: Phase) {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .phase = phase;
    }
}

fn announce(state: &AppState) {
    if let Some(catalog) = state.remote_auth() {
        catalog.announce();
    }
    crate::routes::remote_auth::emit_device_list_changed(state);
}

fn failure() -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "could not start device enrollment",
    )
    .with_code("enrollment_failed")
}

fn material_error(error: TlsError) -> ApiError {
    match error {
        TlsError::NotInitialized => ApiError::new(
            StatusCode::CONFLICT,
            "mTLS is not initialized on this host; run hotsheet-cli cert init",
        )
        .with_code("tls_not_initialized"),
        TlsError::InvalidName(_) => ApiError::new(
            StatusCode::BAD_REQUEST,
            "use 1–64 letters, digits, '.', '_' or '-', starting with a letter or digit",
        )
        .with_code("invalid_name"),
        TlsError::DeviceExists(_) => ApiError::new(
            StatusCode::CONFLICT,
            "a certificate with this name already exists; choose another name or renew it",
        )
        .with_code("device_exists"),
        _ => failure(),
    }
}

/// Select only a signed SAN. If exactly one off-loopback name is configured, prefer it.
/// Otherwise an explicit choice is required, or localhost is used for a loopback-only leaf.
fn select_host(hosts: &[String], requested: Option<&str>) -> Result<String, ApiError> {
    if let Some(requested) = requested {
        let canonical = requested
            .parse::<IpAddr>()
            .map_or_else(|_| requested.to_ascii_lowercase(), |ip| ip.to_string());
        if hosts.contains(&canonical) {
            return Ok(canonical);
        }
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "choose a host name or IP from the host certificate",
        )
        .with_code("enrollment_host_invalid"));
    }
    let external: Vec<_> = hosts
        .iter()
        .filter(|host| {
            host.as_str() != "localhost" && !host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
        })
        .collect();
    match external.as_slice() {
        [host] => Ok((*host).clone()),
        [] => hosts.first().cloned().ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "the host certificate has no concrete enrollment address",
            )
            .with_code("enrollment_host_invalid")
        }),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!(
                "choose --host from the host certificate: {}",
                hosts.join(", ")
            ),
        )
        .with_code("enrollment_host_required")),
    }
}

fn stopping() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "the host is stopping or preparing to restart",
    )
    .with_code("server_stopping")
}

fn no_store(response: &mut Response) {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
}

async fn protect_response(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response = next.run(request).await;
    no_store(&mut response);
    response
}

/// Trusted host or local-grant administrator only. The URL and passphrase leave this route
/// once, with the same authorization as the existing `.p12` renewal export.
pub(crate) async fn start(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(request): Json<StartRequest>,
) -> Result<Response, ApiError> {
    crate::routes::remote_auth::require_local_manager(&state, &headers, peer.as_ref())?;
    if request.role == DeviceRole::Deny || !(1..=MAX_TTL_SECONDS).contains(&request.ttl_seconds) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "enrollment needs a read-only or read-write role and a lifetime of 1–600 seconds",
        )
        .with_code("enrollment_invalid"));
    }
    let Some(guard) = state
        .begin_background_work()
        .filter(|_| !state.is_stopping())
    else {
        return Err(stopping());
    };
    let paths = state.tls_paths();
    let name = request.name.clone();
    let requested = request.host;
    let ttl = Duration::from_secs(request.ttl_seconds);
    let (paths, host, config, ca_fingerprint) = tokio::task::spawn_blocking(move || {
        hotsheet_tls::enrollment::check_name(&paths, &name).map_err(material_error)?;
        let now = crate::remote_auth::wall_clock();
        let leaf = hotsheet_tls::host_certificate(&paths, now)
            .map_err(material_error)?
            .ok_or_else(failure)?;
        if leaf.issued_at > now || leaf.expires_at <= now + ttl.as_secs() as i64 {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "renew the host certificate before enrolling devices",
            )
            .with_code("host_certificate_expired"));
        }
        let hosts = hotsheet_tls::enrollment::hosts(&paths).map_err(material_error)?;
        let host = select_host(&hosts, requested.as_deref())?;
        let config = crate::tls::build_https_server_config(&paths).map_err(|_| failure())?;
        let ca_fingerprint =
            hotsheet_tls::enrollment::ca_fingerprint(&paths).map_err(material_error)?;
        Ok::<_, ApiError>((paths, host, config, ca_fingerprint))
    })
    .await
    .map_err(|_| failure())??;
    let listener = tokio::time::timeout(HANDSHAKE_TIMEOUT, TcpListener::bind((host.as_str(), 0)))
        .await
        .map_err(|_| failure())?
        .map_err(|_| {
            ApiError::new(
                StatusCode::CONFLICT,
                "the selected certificate host is not a bindable local address",
            )
            .with_code("enrollment_bind_failed")
        })?;
    let bound = listener.local_addr().map_err(|_| failure())?;
    if bound.ip().is_unspecified() || bound.ip().is_multicast() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "the selected certificate host must resolve to a concrete local address",
        )
        .with_code("enrollment_bind_failed"));
    }
    let port = bound.port();
    if state.is_stopping() {
        return Err(stopping());
    }
    let mut random = [0; 32];
    getrandom::fill(&mut random).map_err(|_| failure())?;
    let token = SecretString::new(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random));
    random.fill(0);
    let passphrase = hotsheet_tls::generate_passphrase().map_err(|_| failure())?;
    let authority = if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]")
    } else {
        host.clone()
    };
    let url = SecretString::new(format!(
        "https://{authority}:{port}/enroll/{}#ca-sha256={ca_fingerprint}",
        token.expose()
    ));
    let view = View {
        id: ulid::Ulid::new(),
        name: request.name,
        role: request.role,
        host,
        expires_at: crate::remote_auth::wall_clock() + request.ttl_seconds as i64,
        phase: Phase::Ready,
    };
    let session = Arc::new(Session {
        view: view.clone(),
        deadline: Instant::now() + ttl,
        paths,
        state: Mutex::new(SessionState {
            phase: Phase::Ready,
            pending: Some(Pending {
                digest: Sha256::digest(token.expose().as_bytes()).into(),
                passphrase: passphrase.clone(),
            }),
        }),
        stop: watch::channel(false).0,
    });
    state.enrollment.install(session.clone())?;
    announce(&state);
    let epoch = state.change_epoch;
    let revision = state
        .remote_auth()
        .map(crate::remote_auth::RemoteAuth::revision);
    tokio::spawn(async move {
        serve(listener, config, state, session).await;
        drop(guard);
    });
    let mut response = (
        StatusCode::CREATED,
        Json(Started {
            view,
            url,
            passphrase,
            ca_fingerprint,
            epoch,
            revision,
        }),
    )
        .into_response();
    no_store(&mut response);
    Ok(response)
}

pub(crate) async fn cancel(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Path(id): Path<ulid::Ulid>,
) -> Result<StatusCode, ApiError> {
    crate::routes::remote_auth::require_local_manager(&state, &headers, peer.as_ref())?;
    if state.enrollment.cancel(id) {
        announce(&state);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Clone)]
struct DownloadState {
    host: AppState,
    session: Arc<Session>,
}

/// The only route on the temporary listener. Do not let Axum's implicit HEAD or a preflight
/// request consume the capability. No private information is returned on a rejected request.
async fn download(
    State(state): State<DownloadState>,
    method: Method,
    Path(token): Path<SecretString>,
) -> Response {
    if method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let Some(guard) = state
        .host
        .begin_background_work()
        .filter(|_| !state.host.is_stopping())
    else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some(pending) = state.session.redeem(token.expose()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    announce(&state.host);
    let session = state.session.clone();
    let name = session.view.name.clone();
    // Own the material operation independently of the connection: closing a browser or the
    // listener during issuance must not abandon the state transition or leak another key.
    let job = tokio::spawn(async move {
        let issue = session.clone();
        let result = tokio::task::spawn_blocking(move || {
            hotsheet_tls::enrollment::issue_package(
                &issue.paths,
                &issue.view.name,
                issue.view.role,
                pending.passphrase.expose(),
                crate::remote_auth::wall_clock(),
            )
        })
        .await;
        let package = match result {
            Ok(Ok(package)) => {
                session.finish_redemption(Phase::Downloaded);
                Some(package)
            }
            _ => {
                session.finish_redemption(Phase::Failed);
                None
            }
        };
        announce(&state.host);
        drop(guard);
        package
    });
    let Ok(Some(package)) = job.await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut response = (
        [
            (header::CONTENT_TYPE, hotsheet_tls::P12_MEDIA_TYPE),
            (
                header::CONTENT_DISPOSITION,
                &format!(
                    "attachment; filename=\"{}\"",
                    hotsheet_tls::p12_file_name(&name, false)
                ),
            ),
        ],
        package,
    )
        .into_response();
    no_store(&mut response);
    response
}

async fn serve(
    listener: TcpListener,
    config: rustls::ServerConfig,
    host: AppState,
    session: Arc<Session>,
) {
    let app = Router::new()
        .route("/enroll/{token}", axum::routing::get(download))
        .layer(axum::middleware::from_fn(protect_response))
        .with_state(DownloadState {
            host: host.clone(),
            session: session.clone(),
        });
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let mut connections = JoinSet::new();
    let mut stop = session.stop.subscribe();
    loop {
        tokio::select! {
            biased;
            _ = stop.wait_for(|stop| *stop) => break,
            _ = tokio::time::sleep_until(session.deadline) => {
                if session.end_pending(Phase::Expired) { announce(&host); }
                break;
            }
            _ = host.stopping() => {
                if session.end_pending(Phase::Cancelled) { announce(&host); }
                break;
            }
            _ = connections.join_next(), if !connections.is_empty() => {},
            accepted = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                let Ok((stream, _)) = accepted else {
                    if session.end_pending(Phase::Failed) { announce(&host); }
                    break;
                };
                let acceptor = acceptor.clone();
                let app = app.clone();
                let mut stop = session.stop.subscribe();
                connections.spawn(async move {
                    let tls = tokio::select! {
                        _ = stop.wait_for(|stop| *stop) => return,
                        result = tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream)) => {
                            let Ok(Ok(tls)) = result else { return };
                            tls
                        }
                    };
                    let connection = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HANDSHAKE_TIMEOUT)
                        .keep_alive(false)
                        .serve_connection(TokioIo::new(tls), TowerToHyperService::new(app));
                    let mut connection = std::pin::pin!(connection);
                    tokio::select! {
                        _ = connection.as_mut() => {},
                        () = async {
                            let _ = stop.wait_for(|stop| *stop).await; // HS2-KQ8NEP: a dropped sender also stops this connection.
                        } => {
                            connection.as_mut().graceful_shutdown();
                            let _ = connection.await; // HS2-KQ8NEP: a disconnected peer has no remaining response to drain.
                        }
                    }
                });
            }
        }
    }
    drop(listener);
    // Every handshake and connection belongs to this task. The winning request gets a
    // bounded drain to send its response; other connections cannot hold the listener open.
    if tokio::time::timeout(DRAIN_TIMEOUT, async {
        while connections.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        connections.abort_all();
        while connections.join_next().await.is_some() {}
    }
}
