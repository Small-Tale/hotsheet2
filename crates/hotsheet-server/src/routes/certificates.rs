//! HS2-MSXYJN: mTLS certificate expiry and device-pulled renewal (docs/08 §8.2.2).
//!
//! A device asks, and collects, over its own mTLS connection: `GET /cert-renewal` (its own
//! certificate's lifetime), `POST /cert-renewal` (ask the host) and `POST /cert-renewal/fetch`
//! (the approved leaf and key, answered only to the older leaf the approval replaces).
//! `POST /cert-renewal/fetch-p12` (HS2-9RNVS5) hands a browser using an OS-installed
//! certificate the same renewal once, as a password-protected `.p12`. The verified handshake
//! fingerprint is the only identity these routes accept.
//!
//! The host manages certificates beside paired sessions, with the same manager check:
//! `/remote-auth/owner/certificates/{name}` (renew, role, revoke) and
//! `/remote-auth/owner/host-certificate/renew`. The device list carries the rows.
//! `/remote-auth/owner/certificates/{name}/export` (HS2-6GZ1XX) hands an approved renewal
//! over once, to the trusted host or a local-grant admin session only;
//! `/remote-auth/owner/certificates/{name}/export-p12` (HS2-KQ8NEP) hands the same one-time
//! export over as a password-protected `.p12` with a generated passphrase.

use axum::Extension;
use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api_error::ApiError;
use crate::tls::CertificateFingerprint;
use hotsheet_tls::{CertificateInfo, CertificateState, HostCertificateInfo, TlsError};

type Peer = Option<Extension<ConnectInfo<std::net::SocketAddr>>>;

fn storage(error: TlsError) -> ApiError {
    match error {
        TlsError::NoSuchDevice(_) => {
            ApiError::new(StatusCode::NOT_FOUND, "certificate not found").with_code("not_found")
        }
        TlsError::NotInitialized => ApiError::new(
            StatusCode::CONFLICT,
            "mTLS is not initialized on this host; run hotsheet-cli cert init",
        )
        .with_code("tls_not_initialized"),
        TlsError::NoRenewal(_) => ApiError::new(
            StatusCode::CONFLICT,
            "no approved renewal waits for this certificate; choose Renew Certificate first",
        )
        .with_code("no_renewal"),
        TlsError::AlreadyExported(_) => ApiError::new(
            StatusCode::CONFLICT,
            "this renewal was already downloaded; choose Renew Certificate to issue a fresh one (the downloaded one is revoked)",
        )
        .with_code("already_exported"),
        TlsError::AlreadyCollected(_) => ApiError::new(
            StatusCode::CONFLICT,
            "this renewal was already collected; the host chooses Renew Certificate to issue a fresh one (the collected one is revoked)",
        )
        .with_code("already_collected"),
        error => {
            tracing::warn!("certificate storage failed: {error}");
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "certificate storage failed",
            )
        }
    }
}

/// Run certificate file work off the async workers.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work).await.map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "certificate storage failed",
        )
    })?
}

/// The device list and its managers learn about a change.
fn announce(state: &AppState) {
    if let Some(catalog) = state.remote_auth() {
        catalog.announce();
    }
    crate::routes::remote_auth::emit_device_list_changed(state);
}

/// The rows App Settings → Devices shows: unrevoked device certificates and the host leaf,
/// or `None` on a host without mTLS material. A read failure leaves them out, logged.
pub(crate) fn device_list_rows(
    state: &AppState,
    now: i64,
) -> (Option<Vec<CertificateInfo>>, Option<HostCertificateInfo>) {
    let paths = state.tls_paths();
    if !paths.is_initialized() {
        return (None, None);
    }
    let certificates = match hotsheet_tls::list_certificates(&paths, now) {
        Ok(list) => Some(
            list.into_iter()
                .filter(|info| info.state != CertificateState::Revoked)
                .collect(),
        ),
        Err(error) => {
            tracing::warn!("could not list device certificates: {error}");
            None
        }
    };
    let host = hotsheet_tls::host_certificate(&paths, now).unwrap_or_else(|error| {
        tracing::warn!("could not read the host certificate: {error}");
        None
    });
    (certificates, host)
}

fn presenting(fingerprint: Option<Extension<CertificateFingerprint>>) -> Result<String, ApiError> {
    fingerprint
        .map(|Extension(fingerprint)| fingerprint.0)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::UNAUTHORIZED,
                "a device certificate is required; connect over mTLS",
            )
            .with_code("certificate_required")
        })
}

fn unknown() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "this host does not record the presented certificate",
    )
    .with_code("certificate_unknown")
}

/// The presenting device's own certificate: its lifetime, request and whether an approved
/// renewal waits for it.
pub(crate) async fn device_status(
    State(state): State<AppState>,
    fingerprint: Option<Extension<CertificateFingerprint>>,
) -> Result<Json<hotsheet_tls::DeviceRenewalStatus>, ApiError> {
    let fingerprint = presenting(fingerprint)?;
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    blocking(move || {
        hotsheet_tls::certificate_status(&paths, &fingerprint, now)
            .map_err(storage)?
            .ok_or_else(unknown)
    })
    .await
    .map(Json)
}

/// The presenting device asks the host to renew its certificate; the host approves it in App
/// Settings → Devices or with `hotsheet-cli cert renew`.
pub(crate) async fn device_request(
    State(state): State<AppState>,
    fingerprint: Option<Extension<CertificateFingerprint>>,
) -> Result<(StatusCode, Json<hotsheet_tls::DeviceRenewalStatus>), ApiError> {
    let fingerprint = presenting(fingerprint)?;
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    let status = blocking(move || {
        hotsheet_tls::request_renewal(&paths, &fingerprint, now)
            .map_err(storage)?
            .ok_or_else(unknown)
    })
    .await?;
    announce(&state);
    Ok((StatusCode::ACCEPTED, Json(status)))
}

/// The approved certificate and key, for the older leaf the approval replaces only.
#[derive(Serialize)]
pub(crate) struct RenewedCertificate {
    name: String,
    fingerprint: String,
    cert_pem: String,
    key_pem: hotsheet_sync::secret::SecretString,
    ca_pem: String,
}

pub(crate) async fn device_fetch(
    State(state): State<AppState>,
    fingerprint: Option<Extension<CertificateFingerprint>>,
) -> Result<Response, ApiError> {
    let fingerprint = presenting(fingerprint)?;
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    let renewed = blocking(move || {
        hotsheet_tls::fetch_renewal(&paths, &fingerprint, now)
            .map_err(storage)?
            .ok_or_else(no_renewal)
    })
    .await?;
    announce(&state);
    let mut response = Json(RenewedCertificate {
        name: renewed.name,
        fingerprint: renewed.fingerprint,
        cert_pem: renewed.cert_pem,
        key_pem: renewed.key_pem,
        ca_pem: renewed.ca_pem,
    })
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

fn no_renewal() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "no approved renewal waits for this certificate",
    )
    .with_code("no_renewal")
}

/// Download Renewed Certificate (HS2-9RNVS5): the presenting device's approved renewal, once,
/// as a password-protected `.p12` in the [`P12Export`] shape. A browser using an OS-installed
/// certificate cannot store PEM itself, so it imports this archive instead. The identity rule
/// is [`device_fetch`]'s: only the older certificate the approval replaces, refused with the
/// same codes before approval. The collection is recorded under the TLS lock: a repeat, or a
/// request after a PEM fetch or host export handed the key out, is refused with 409
/// `already_collected`, and the host's Renew Certificate recovers. The answer is never cached;
/// the passphrase is generated for it alone and neither is logged or kept.
pub(crate) async fn device_fetch_p12(
    State(state): State<AppState>,
    fingerprint: Option<Extension<CertificateFingerprint>>,
) -> Result<Response, ApiError> {
    let fingerprint = presenting(fingerprint)?;
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    let export = blocking(move || {
        // Generated before the collection is recorded, so a failing random source consumes
        // nothing.
        let passphrase = hotsheet_tls::generate_passphrase().map_err(|error| {
            tracing::warn!("could not generate a .p12 passphrase: {error}");
            storage_failed()
        })?;
        let device = hotsheet_tls::collect_renewal(&paths, &fingerprint, now)
            .map_err(storage)?
            .ok_or_else(no_renewal)?;
        p12_export(device, passphrase)
    })
    .await?;
    announce(&state);
    Ok(p12_response(export))
}

fn named(name: &str) -> Result<String, ApiError> {
    if hotsheet_tls::valid_device_name(name) {
        Ok(name.to_owned())
    } else {
        Err(ApiError::new(StatusCode::NOT_FOUND, "certificate not found").with_code("not_found"))
    }
}

/// Renew Certificate: approve a renewal, requested or not, before or after expiry.
pub(crate) async fn owner_renew(
    State(state): State<AppState>,
    peer: Peer,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<CertificateInfo>, ApiError> {
    crate::routes::remote_auth::require_manager(&state, &headers, peer.as_ref())?;
    let name = named(&name)?;
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    let renewed =
        blocking(move || hotsheet_tls::approve_renewal(&paths, &name, now).map_err(storage))
            .await?;
    announce(&state);
    Ok(Json(renewed))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CertificateChange {
    role: CertificateRole,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum CertificateRole {
    ReadOnly,
    ReadWrite,
}

/// Make Read-Only / Allow Changes. Creating the ACL keeps every other certificate read-write.
pub(crate) async fn owner_change(
    State(state): State<AppState>,
    peer: Peer,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(change): Json<CertificateChange>,
) -> Result<StatusCode, ApiError> {
    crate::routes::remote_auth::require_manager(&state, &headers, peer.as_ref())?;
    let name = named(&name)?;
    let role = match change.role {
        CertificateRole::ReadOnly => hotsheet_tls::DeviceRole::ReadOnly,
        CertificateRole::ReadWrite => hotsheet_tls::DeviceRole::ReadWrite,
    };
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    blocking(move || {
        hotsheet_tls::set_device_role_seeded(&paths, &name, role, now).map_err(storage)
    })
    .await?;
    announce(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// Revoke a device certificate, and mid-renewal the older leaf too.
pub(crate) async fn owner_revoke(
    State(state): State<AppState>,
    peer: Peer,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    crate::routes::remote_auth::require_manager(&state, &headers, peer.as_ref())?;
    let name = named(&name)?;
    let paths = state.tls_paths();
    blocking(move || hotsheet_tls::revoke_device(&paths, &name).map_err(storage)).await?;
    announce(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// The attachment name of a renewal export; `name` is a checked device name (letters, digits,
/// `.`, `_`, `-`), so it needs no quoting beyond the header's own.
pub(crate) fn export_file_name(name: &str) -> String {
    format!("{name}-renewal.json")
}

/// Download Renewal (HS2-6GZ1XX): the approved renewal as the private pairing bundle
/// `hotsheet-cli cert export` writes, handed over once. Only the trusted host or an admin
/// session with the local grant may ask; the export is recorded under the TLS lock, so a
/// second request is refused with 409 `already_exported`. The answer is never cached and the
/// bundle is never logged.
pub(crate) async fn owner_export(
    State(state): State<AppState>,
    peer: Peer,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    crate::routes::remote_auth::require_local_manager(&state, &headers, peer.as_ref())?;
    let name = named(&name)?;
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    let home = state.machine_home().to_path_buf();
    let file = export_file_name(&name);
    let contents = blocking(move || {
        if !paths.is_initialized() {
            return Err(storage(TlsError::NotInitialized));
        }
        let identity = hotsheet_ticketing::remote_servers::server_identity(&home, || {
            ulid::Ulid::new().to_string()
        })
        .map_err(|error| {
            tracing::warn!("could not read the server identity for a renewal export: {error}");
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "certificate storage failed",
            )
        })?;
        let device = hotsheet_tls::export_renewal(&paths, &name, now).map_err(storage)?;
        let bundle =
            hotsheet_remotes::pairing_bundle(&device, identity.server_id, None).map_err(|_| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "certificate storage failed",
                )
            })?;
        serde_json::to_vec_pretty(&bundle).map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "certificate storage failed",
            )
        })
    })
    .await?;
    announce(&state);
    let disposition =
        HeaderValue::from_str(&format!("attachment; filename=\"{file}\"")).map_err(|_| {
            ApiError::new(StatusCode::NOT_FOUND, "certificate not found").with_code("not_found")
        })?;
    let mut response = (StatusCode::OK, contents).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(header::CONTENT_DISPOSITION, disposition);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

/// Download Renewal as `.p12` (HS2-KQ8NEP): the answer of [`owner_export_p12`], and of the
/// device's own [`device_fetch_p12`] (HS2-9RNVS5).
#[derive(Serialize)]
pub(crate) struct P12Export {
    /// The suggested file name, `<name>-renewal.p12`.
    file_name: String,
    /// `application/x-pkcs12`.
    media_type: &'static str,
    /// The PKCS#12 archive, standard base64.
    p12_base64: hotsheet_sync::secret::SecretString,
    /// The generated passphrase, answered this once and stored nowhere.
    passphrase: hotsheet_sync::secret::SecretString,
    /// The key's friendly name, the device name.
    friendly_name: String,
    fingerprint: String,
    algorithm: &'static str,
}

/// Download Renewal as a password-protected PKCS#12 package (HS2-KQ8NEP), for a device that
/// imports a client identity through its system or browser. The same one-time export as
/// [`owner_export`] under the same check: one export per approval in either format, so a second
/// request in either format is refused with 409 `already_exported`. The host generates the
/// passphrase and answers it once beside the archive, as JSON, never cached; neither is logged
/// or kept.
pub(crate) async fn owner_export_p12(
    State(state): State<AppState>,
    peer: Peer,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    crate::routes::remote_auth::require_local_manager(&state, &headers, peer.as_ref())?;
    let name = named(&name)?;
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    let export = blocking(move || {
        if !paths.is_initialized() {
            return Err(storage(TlsError::NotInitialized));
        }
        // Generated before the export is recorded, so a failing random source consumes nothing.
        let passphrase = hotsheet_tls::generate_passphrase().map_err(|error| {
            tracing::warn!("could not generate a .p12 passphrase: {error}");
            storage_failed()
        })?;
        let device = hotsheet_tls::export_renewal(&paths, &name, now).map_err(storage)?;
        p12_export(device, passphrase)
    })
    .await?;
    announce(&state);
    Ok(p12_response(export))
}

fn storage_failed() -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "certificate storage failed",
    )
}

/// Package a handed-over renewal under `passphrase` in the [`P12Export`] shape.
fn p12_export(
    device: hotsheet_tls::DeviceCert,
    passphrase: hotsheet_sync::secret::SecretString,
) -> Result<P12Export, ApiError> {
    let p12 = hotsheet_tls::package_device(&device, passphrase.expose()).map_err(|error| {
        tracing::warn!("could not package a renewal as .p12: {error}");
        storage_failed()
    })?;
    use base64::Engine as _;
    Ok(P12Export {
        file_name: hotsheet_tls::p12_file_name(&device.name, true),
        media_type: hotsheet_tls::P12_MEDIA_TYPE,
        p12_base64: base64::engine::general_purpose::STANDARD.encode(p12).into(),
        passphrase,
        friendly_name: device.name.clone(),
        fingerprint: device.fingerprint,
        algorithm: hotsheet_tls::P12_ALGORITHM,
    })
}

/// A `.p12` answer is JSON that is never cached or sniffed.
fn p12_response(export: P12Export) -> Response {
    let mut response = Json(export).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// Re-sign the host leaf with the same CA; the mTLS listener uses it from its next handshake.
pub(crate) async fn owner_renew_host(
    State(state): State<AppState>,
    peer: Peer,
    headers: HeaderMap,
) -> Result<Json<HostCertificateInfo>, ApiError> {
    crate::routes::remote_auth::require_manager(&state, &headers, peer.as_ref())?;
    let now = crate::routes::remote_auth::now(&state);
    let paths = state.tls_paths();
    let renewed = blocking(move || hotsheet_tls::renew_host(&paths, now).map_err(storage)).await?;
    announce(&state);
    Ok(Json(renewed))
}
