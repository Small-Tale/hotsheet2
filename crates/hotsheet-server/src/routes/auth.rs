//! Secret / primary-store authentication middleware.

use crate::AppState;
use crate::api_error::ApiError;
use axum::extract::ConnectInfo;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{Extensions, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;

// ---- auth ------------------------------------------------------------------------

/// Routes that read or write the primary store without a checkout or hosted-store id.
/// Keep project/store-scoped routes available when only the primary path was replaced.
fn primary_store_route(path: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "/tickets",
        "/claim-next",
        "/batch",
        "/groups",
        "/setup",
        "/analytics",
        "/confidence-report",
        "/phase-report",
        "/commands",
        "/command-groups",
        "/command-runs",
        "/views",
        "/activity",
        "/ai-settings",
        "/terminal-settings",
        "/provider-connections",
    ];
    path == "/providers"
        || PREFIXES.iter().any(|prefix| {
            path == *prefix
                || path
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
}

// ---- host access (HS2-S8R3PD) ----------------------------------------------------

/// How [`require_secret`] authenticated a request. It is inserted on every request the
/// middleware admits, so a handler can tell the trusted host from a remote browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Caller {
    /// The machine secret from an allowed (loopback or local-listener) peer.
    LocalBearer,
    /// A client certificate accepted by the TLS listener.
    Certificate,
    /// A paired browser session; `local` is its host-trust grant (HS2-85W6BE).
    BrowserSession { local: bool },
}

/// HS2-CRBR8X: who sent a request, as the hosting machine's session journal names it:
/// `cert-<fingerprint>` for a device certificate, `browser-<device id>` for a paired
/// browser, `local` for the machine secret. Inserted beside [`Caller`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Requester(pub(crate) String);

impl Caller {
    /// Whether this caller may act on the host machine itself: launch a host application
    /// (difftool, open, reveal) or name an arbitrary host path. A request that never passed
    /// [`require_secret`] carries no caller and is refused.
    ///
    /// HS2-QGDQRV (maintainer choice 1): a device certificate belongs to a remote device, so
    /// it needs the same explicit grant as a remote browser session. Certificates carry no
    /// host grant, so only the machine secret and a local-grant session pass.
    pub(crate) fn host_trusted(caller: Option<&Self>) -> bool {
        matches!(
            caller,
            Some(Self::LocalBearer | Self::BrowserSession { local: true })
        )
    }

    /// Whether this caller may register a checkout (`POST /checkouts`). Registration only
    /// records a checkout root and its sources and starts no host program, so a headless
    /// remote CLI authenticated by its device certificate keeps it (HS2-QGDQRV). A browser
    /// session still needs the local grant.
    pub(crate) fn may_register_checkout(caller: Option<&Self>) -> bool {
        Self::host_trusted(caller) || matches!(caller, Some(Self::Certificate))
    }
}

/// A route only this machine's own callers may use (HS2-35J75Q): remote registry
/// administration (`/remotes`, the same set the mTLS listener fences to loopback peers) and
/// the orchestration machine paths. Both the literal path and the matched route decide, as
/// in the TLS listener's check.
fn machine_local_route(req: &Request) -> bool {
    let local = |path: &str| {
        path == "/remotes"
            || path.starts_with("/remotes/")
            || hotsheet_ticketing::orchestration::transport_paths::is_machine_path(path)
    };
    local(req.uri().path())
        || req
            .extensions()
            .get::<axum::extract::MatchedPath>()
            .is_some_and(|path| local(path.as_str()))
}

/// Stable error code for [`host_access_required`].
pub(crate) const HOST_ACCESS_REQUIRED_CODE: &str = "host_access_required";

/// The refusal a remote browser session without the local grant gets from a host-only route.
pub(crate) fn host_access_required() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "this action runs on the computer hosting Hot Sheet and needs host access for this device",
    )
    .with_code(HOST_ACCESS_REQUIRED_CODE)
}

/// The one server-side check for host-only routes (HS2-S8R3PD). The browser bridge hides its
/// own host-only routes, but every project API route is reachable through its proxy, so the
/// server refuses host-launching and arbitrary-host-path routes itself.
pub(crate) fn require_host_access(extensions: &Extensions) -> Result<(), ApiError> {
    if Caller::host_trusted(extensions.get::<Caller>()) {
        Ok(())
    } else {
        Err(host_access_required())
    }
}

/// Extractor for a route that always acts on the host. List it before the body so a refused
/// request never reaches checkout resolution or body parsing.
pub(crate) struct HostAccess;

impl<S: Send + Sync> FromRequestParts<S> for HostAccess {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        require_host_access(&parts.extensions).map(|()| Self)
    }
}

/// Extractor for a route that acts on the host only for some bodies (a Git ticket source's
/// locator is a host path; another provider's locator is not). Call [`HostTrust::require`]
/// on that branch.
pub(crate) struct HostTrust(Result<(), ApiError>);

impl HostTrust {
    pub(crate) fn require(self) -> Result<(), ApiError> {
        self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for HostTrust {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(require_host_access(&parts.extensions)))
    }
}

/// Extractor for checkout registration (HS2-QGDQRV): host-trusted callers plus device
/// certificates. Only `register_checkout` takes it; a policy test pins that.
pub(crate) struct CheckoutRegistration;

impl<S: Send + Sync> FromRequestParts<S> for CheckoutRegistration {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if Caller::may_register_checkout(parts.extensions.get::<Caller>()) {
            Ok(Self)
        } else {
            Err(host_access_required())
        }
    }
}

pub(crate) async fn require_secret(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let presented = req
        .headers()
        .get("x-hotsheet-secret")
        .and_then(|v| v.to_str().ok());
    let is_mutation = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    let peer = req
        .extensions()
        .get::<ConnectInfo<std::net::SocketAddr>>()
        .map(|info| info.0);
    let certificate = req
        .extensions()
        .get::<crate::tls::CertificateAuthenticated>()
        .is_some();
    let (caller, requester) = if certificate {
        let device = req
            .extensions()
            .get::<crate::tls::CertificateFingerprint>()
            .map_or_else(|| "cert".to_owned(), |device| format!("cert-{}", device.0));
        (Caller::Certificate, device)
    } else if presented == Some(state.secret.expose()) && state.local_bearer_allowed(peer) {
        (Caller::LocalBearer, "local".to_owned())
    } else {
        let device =
            crate::routes::remote_auth::session(&state, req.headers(), is_mutation, false)?;
        (
            Caller::BrowserSession {
                local: device.local,
            },
            format!("browser-{}", device.id),
        )
    };
    // HS2-35J75Q: remote registry administration and this machine's orchestration paths
    // are the host's own. The mTLS listener refuses them to an off-box peer, but a plain
    // HTTP listener and the remote-mode browser bridge (which reaches the loopback
    // listener) have no such layer, so the session caller is refused here, for every
    // listener, before the handler runs. A local-grant session is this computer's trust.
    if caller == (Caller::BrowserSession { local: false }) && machine_local_route(&req) {
        return Err(host_access_required());
    }
    req.extensions_mut().insert(caller);
    req.extensions_mut().insert(Requester(requester));
    if primary_store_route(req.uri().path()) {
        state.require_primary_store_identity()?;
    }
    let is_restart = req.uri().path() == "/lifecycle/restart";
    // HS2-RFJ1GN: compaction closes admission itself, then checks quiescence. Counting
    // its own request as an active mutation would make that check always fail.
    let manages_repository_admission = req.method() == Method::POST
        && req.uri().path().starts_with("/checkouts/")
        && ["/repository/compaction", "/repository/attachment-repair"]
            .iter()
            .any(|suffix| req.uri().path().ends_with(suffix));
    let _mutation = if is_mutation && !is_restart && !manages_repository_admission {
        Some(state.begin_mutation().ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "server is quiescing for a safe restart; retry after reconnecting",
            )
        })?)
    } else {
        None
    };
    Ok(next.run(req).await)
}

#[cfg(test)]
mod primary_store_route_tests {
    use super::primary_store_route;

    #[test]
    fn guards_primary_data_without_capturing_scoped_or_machine_routes() {
        for path in [
            "/tickets",
            "/tickets/HS-123/close",
            "/claim-next",
            "/batch",
            "/providers",
            "/provider-connections/github",
            "/analytics/tickets",
            "/commands/one/run",
            "/activity",
            "/terminal-settings",
        ] {
            assert!(primary_store_route(path), "{path}");
        }
        for path in [
            "/checkouts/project/tickets",
            "/stores/store/tickets",
            "/providers/github/tickets",
            "/projects/open",
            "/compatibility",
            "/permissions",
            "/terminals",
            "/tickets-extra",
        ] {
            assert!(!primary_store_route(path), "{path}");
        }
    }
}

#[cfg(test)]
mod host_access_tests {
    use super::{Caller, require_host_access};

    /// HS2-QGDQRV: checkout registration adds device certificates to the host-trusted
    /// callers and nothing else.
    #[test]
    fn hs2_qgdqrv_checkout_registration_admits_certificates_but_not_plain_sessions() {
        for (caller, admitted) in [
            (None, false),
            (Some(Caller::LocalBearer), true),
            (Some(Caller::Certificate), true),
            (Some(Caller::BrowserSession { local: true }), true),
            (Some(Caller::BrowserSession { local: false }), false),
        ] {
            assert_eq!(
                Caller::may_register_checkout(caller.as_ref()),
                admitted,
                "{caller:?}"
            );
        }
    }

    /// HS2-QGDQRV policy: the certificate exception covers checkout registration only. A
    /// handler that takes `CheckoutRegistration` must be `register_checkout`.
    #[test]
    fn hs2_qgdqrv_only_register_checkout_takes_checkout_registration() {
        let routes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/routes");
        let mut pending = vec![routes];
        let mut found = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                let production = source.split("#[cfg(test)]").next().unwrap_or_default();
                for handler in production.split("pub(crate) async fn ").skip(1) {
                    let signature = handler.split(") ->").next().unwrap_or_default();
                    if signature.contains("CheckoutRegistration") {
                        found.push(handler.split('(').next().unwrap_or_default().to_owned());
                    }
                }
            }
        }
        assert_eq!(found, ["register_checkout"]);
    }
    use axum::http::{Extensions, StatusCode};

    #[test]
    fn hs2_s8r3pd_only_host_trusted_callers_pass() {
        // HS2-QGDQRV: a device certificate is refused like a session without the grant.
        for (caller, trusted) in [
            (None, false),
            (Some(Caller::LocalBearer), true),
            (Some(Caller::Certificate), false),
            (Some(Caller::BrowserSession { local: true }), true),
            (Some(Caller::BrowserSession { local: false }), false),
        ] {
            let mut extensions = Extensions::new();
            if let Some(caller) = caller {
                extensions.insert(caller);
            }
            match require_host_access(&extensions) {
                Ok(()) => assert!(trusted, "{caller:?}"),
                Err(error) => {
                    assert!(!trusted, "{caller:?}");
                    assert_eq!(error.status, StatusCode::FORBIDDEN);
                }
            }
        }
    }

    /// HS2-S8R3PD policy: a route handler that starts a host program must take the
    /// `HostAccess` extractor, so a new launcher cannot skip the shared check.
    #[test]
    fn hs2_s8r3pd_every_host_launching_handler_takes_host_access() {
        const LAUNCHERS: &[&str] = &[
            "repository_browser::act_on_host_path(",
            "repository_browser::act_on_file(",
            "code_review::launch(",
            "code_review::launch_repository(",
        ];
        let routes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/routes");
        let mut pending = vec![routes];
        let mut launching = 0;
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                // Production code only: test modules (this one included) name the launchers.
                let production = source.split("#[cfg(test)]").next().unwrap_or_default();
                for handler in production.split("pub(crate) async fn ").skip(1) {
                    if !LAUNCHERS.iter().any(|launcher| handler.contains(launcher)) {
                        continue;
                    }
                    launching += 1;
                    let signature = handler.split(") ->").next().unwrap_or_default();
                    let name = handler.split('(').next().unwrap_or_default();
                    assert!(
                        signature.contains("HostAccess"),
                        "{}: `{name}` launches a host program without HostAccess",
                        path.display()
                    );
                }
            }
        }
        assert_eq!(
            launching, 5,
            "host-launching handlers changed; review the inventory"
        );
    }

    /// HS2-JTBA4F policy: a handler that writes to a host path its caller names must take
    /// `HostAccess` too. The inventory names each such handler; a handler missing from the
    /// routes, or one without the extractor, fails.
    #[test]
    fn hs2_jtba4f_every_caller_named_host_path_writer_takes_host_access() {
        const HOST_PATH_WRITERS: &[&str] = &[
            "checkout_attachment_repair",
            "execute_checkout_repository_compaction",
        ];
        let routes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/routes");
        let mut pending = vec![routes];
        let mut found = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                let production = source.split("#[cfg(test)]").next().unwrap_or_default();
                for handler in production.split("pub(crate) async fn ").skip(1) {
                    let name = handler.split('(').next().unwrap_or_default();
                    if !HOST_PATH_WRITERS.contains(&name) {
                        continue;
                    }
                    let signature = handler.split(") ->").next().unwrap_or_default();
                    assert!(
                        signature.contains("HostAccess"),
                        "{}: `{name}` writes a caller-named host path without HostAccess",
                        path.display()
                    );
                    found.push(name.to_owned());
                }
            }
        }
        found.sort();
        assert_eq!(
            found, HOST_PATH_WRITERS,
            "a host-path writer was renamed or removed; review the inventory"
        );
    }
}
