//! Local administration of the running server's code-bearing plugins.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_plugin_host::trust::{PinState, Review};
use hotsheet_plugin_host::{PluginStatus, TrustError};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api_error::ApiError;
use crate::code_plugins::{Package, ServerPluginHost};
use crate::routes::auth::HostAccess;

#[derive(Serialize)]
pub(crate) struct PluginList {
    plugins: Vec<PluginSummary>,
}

#[derive(Serialize)]
struct PluginSummary {
    id: String,
    name: String,
    version: String,
    capabilities: Vec<String>,
    packaged: bool,
    digest: Option<String>,
    disclosure: String,
    trust: PluginTrust,
    /// HS2-A14SKY: the author signature and how it compares with this machine's pin.
    signature: SignatureSummary,
    status: SupervisorStatus,
    /// HS2-PGJQQY: the package revisions checkout connections run on this server's
    /// supervisor, apart from the management registration `status` describes.
    attached: Vec<AttachedRevision>,
}

#[derive(Serialize)]
struct AttachedRevision {
    digest: String,
    status: SupervisorStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum PluginTrust {
    Trusted,
    Unapproved,
    Changed,
    /// HS2-A14SKY: the approved bytes' signing key is revoked or expired.
    SignerRefused,
    Unavailable,
}

impl PluginTrust {
    fn label(&self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Unapproved => "not trusted",
            Self::Changed => "changed since trusted",
            Self::SignerRefused => "signing key revoked or expired",
            Self::Unavailable => "trust could not be checked",
        }
    }
}

/// The signer review consent shows, as `plugin verify-signature --json` reports it.
#[derive(Serialize)]
struct SignatureSummary {
    /// `unsigned`, `new_signer`, `pinned`, `signer_changed`, `invalid`, `expired`,
    /// `revoked`, or `unavailable`.
    state: &'static str,
    fingerprint: Option<String>,
    key_expires_at: Option<String>,
    signed_at: Option<String>,
    /// The fingerprint pinned for this id, when one is.
    pinned: Option<String>,
    detail: String,
}

fn signature_summary(review: Option<&Review>, id: &str) -> SignatureSummary {
    let Some(review) = review else {
        return SignatureSummary {
            state: "unavailable",
            fingerprint: None,
            key_expires_at: None,
            signed_at: None,
            pinned: None,
            detail: "the signature could not be checked".to_string(),
        };
    };
    let signer = &review.signer;
    SignatureSummary {
        state: signer.state(),
        fingerprint: signer.signer().map(|s| s.fingerprint.clone()),
        key_expires_at: signer.key_expires_at.clone(),
        signed_at: signer.signer().map(|s| s.signed_at.clone()),
        pinned: match &signer.pin {
            PinState::Changed { pinned } => Some(pinned.fingerprint.clone()),
            PinState::Matches => signer.signer().map(|s| s.fingerprint.clone()),
            _ => None,
        },
        detail: signer.describe(id),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
enum SupervisorStatus {
    Stopped,
    Running {
        pid: u32,
        transport: String,
        version: String,
    },
    BackingOff {
        retry_after_ms: u64,
    },
    CircuitOpen,
}

impl From<PluginStatus> for SupervisorStatus {
    fn from(status: PluginStatus) -> Self {
        match status {
            PluginStatus::Stopped => Self::Stopped,
            PluginStatus::Running {
                pid,
                transport,
                plugin_version,
            } => Self::Running {
                pid,
                transport: transport.name().to_owned(),
                version: plugin_version,
            },
            PluginStatus::BackingOff { retry_in, .. } => Self::BackingOff {
                retry_after_ms: u64::try_from(retry_in.as_millis()).unwrap_or(u64::MAX),
            },
            PluginStatus::CircuitOpen { .. } => Self::CircuitOpen,
        }
    }
}

fn summary(host: &ServerPluginHost, package: Package) -> PluginSummary {
    let store = host.host().trust_store();
    let id = &package.manifest.id;
    // HS2-A14SKY: the digest and its signer review come from one read of the files.
    let review = store.review(id, &package.dir).ok();
    // Display consent only when the parsed manifest belongs to the reviewed bytes.
    let review = review.filter(|review| {
        host.package(id).is_some_and(|current| {
            current.manifest == package.manifest
                && current.dir == package.dir
                && hotsheet_plugin_host::TrustStore::digest(&current.dir)
                    .is_ok_and(|current| current == review.digest)
        })
    });
    let digest = review.as_ref().map(|review| review.digest.clone());
    let trust = match (digest.as_ref(), store.approval(id)) {
        (Some(digest), Ok(Some(approval))) if approval.digest == *digest => {
            match store.check(id, &package.dir) {
                Err(TrustError::KeyRevoked { .. } | TrustError::KeyExpired { .. }) => {
                    PluginTrust::SignerRefused
                }
                _ => PluginTrust::Trusted,
            }
        }
        (Some(_), Ok(Some(_))) => PluginTrust::Changed,
        (Some(_), Ok(None)) => PluginTrust::Unapproved,
        _ => PluginTrust::Unavailable,
    };
    let signature = signature_summary(review.as_ref(), id);
    let (provenance, signer_line) = match (&review, package.packaged) {
        (_, true) => ("packaged first-party".to_string(), None),
        (Some(review), false) => (review.signer.provenance(), Some(review.signer.describe(id))),
        (None, false) => ("third-party".to_string(), None),
    };
    let disclosure = hotsheet_plugin_host::code_plugin::describe_reviewed(
        &package.manifest,
        &package.dir,
        Some(trust.label()),
        digest.as_deref().unwrap_or("unavailable"),
        &provenance,
        signer_line.as_deref(),
    );
    let status = host
        .host()
        .status(&package.manifest.id)
        .map_or(SupervisorStatus::Stopped, SupervisorStatus::from);
    let attached = host
        .host()
        .installed_ticket_source_digests(&package.manifest.id)
        .into_iter()
        .map(|digest| {
            let key =
                hotsheet_plugin_host::installed_ticket_source_key(&package.manifest.id, &digest);
            AttachedRevision {
                status: host
                    .host()
                    .status(&key)
                    .map_or(SupervisorStatus::Stopped, SupervisorStatus::from),
                digest,
            }
        })
        .collect();
    PluginSummary {
        id: package.manifest.id,
        name: package.manifest.display_name,
        version: package.manifest.version,
        capabilities: package.manifest.capabilities,
        packaged: package.packaged,
        digest,
        disclosure,
        trust,
        signature,
        status,
        attached,
    }
}

pub(crate) async fn list(_local: HostAccess, State(state): State<AppState>) -> Json<PluginList> {
    let host = &state.code_plugins;
    Json(PluginList {
        plugins: host
            .list()
            .into_iter()
            .map(|package| summary(host, package))
            .collect(),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TrustPlugin {
    digest: String,
    /// HS2-A14SKY: explicit re-consent to a signer other than the pinned one.
    #[serde(default)]
    accept_new_signer: bool,
}

pub(crate) async fn trust(
    _local: HostAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<TrustPlugin>,
) -> Result<StatusCode, ApiError> {
    if request.digest.len() != 64
        || !request
            .digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "expected the disclosed SHA-256 digest",
        ));
    }
    let package = package(&state, &id)?;
    state
        .code_plugins
        .trust(&package, &request.digest, request.accept_new_signer)
        .map_err(trust_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub(crate) struct Verification {
    issues: Vec<String>,
    notes: Vec<String>,
}

pub(crate) async fn verify(
    _local: HostAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Verification>, ApiError> {
    let package = package(&state, &id)?;
    let report = state.code_plugins.verify(&package).map_err(trust_error)?;
    Ok(Json(Verification {
        issues: report.issues,
        notes: report.notes,
    }))
}

pub(crate) async fn reset_circuit(
    _local: HostAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    package(&state, &id)?;
    let host = state.code_plugins.host();
    host.reset(&id);
    // HS2-PGJQQY: the same package's checkout-attached revisions, and nothing else.
    for digest in host.installed_ticket_source_digests(&id) {
        host.reset(&hotsheet_plugin_host::installed_ticket_source_key(
            &id, &digest,
        ));
    }
    // HS2-V9TA0W, HS2-SC7B2V: and its installed notifier and claim-backend revisions.
    for capability in [
        crate::code_plugins::NOTIFIER,
        crate::code_plugins::CLAIM_BACKEND,
    ] {
        for digest in host.installed_package_digests(capability, &id) {
            host.reset(&hotsheet_plugin_host::installed_package_key(
                capability, &id, &digest,
            ));
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

fn package(state: &AppState, id: &str) -> Result<Package, ApiError> {
    state
        .code_plugins
        .package(id)
        .ok_or_else(|| ApiError::not_found("code-bearing plugin"))
}

fn trust_error(error: TrustError) -> ApiError {
    match error {
        TrustError::Changed { .. } => ApiError::new(
            StatusCode::CONFLICT,
            "plugin bytes changed; review its current disclosure",
        )
        .with_code("plugin_digest_changed"),
        TrustError::NotApproved { .. } => ApiError::new(
            StatusCode::FORBIDDEN,
            "review and trust the plugin before verification",
        )
        .with_code("plugin_trust_required"),
        TrustError::Unreadable(_) => ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "plugin trust could not be checked or saved",
        ),
        // HS2-A14SKY: signer refusals, each with its own code for clients.
        TrustError::SignerChanged { .. } => ApiError::new(
            StatusCode::CONFLICT,
            "plugin signer differs from the pinned signer; re-consent with accept_new_signer",
        )
        .with_code("plugin_signer_changed"),
        TrustError::SignatureInvalid { .. } => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "plugin signature is invalid",
        )
        .with_code("plugin_signature_invalid"),
        TrustError::KeyExpired { .. } | TrustError::KeyRevoked { .. } => ApiError::new(
            StatusCode::FORBIDDEN,
            "plugin signing key is revoked or expired",
        )
        .with_code("plugin_signer_refused"),
    }
}
