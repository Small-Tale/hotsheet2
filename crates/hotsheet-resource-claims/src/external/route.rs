//! Route activation (HS2-EPAEFN): which external claim operations run through the packaged
//! `claim-backends` bridge (`hs-claim-backend`).
//!
//! A [`ClaimBackendRoute`] names the first-party `claim-backends` package and the
//! supervisor that runs it: the server's lifetime supervisor, or one a backend owns for the
//! command that built it (CLI and MCP). Each operation goes through the bridge only when,
//! at that moment, the package is in place, its bytes match a machine approval
//! (docs/38 §38.7) and the bridge completes its handshake. Anything else runs the v1
//! command in process, so an install without an approved package behaves exactly as before.
//!
//! Admission happens before the operation is sent, so a fallback never runs an operation
//! twice. Once admitted, the bridge's answer is the answer: a bridge that dies mid-call is
//! an operation with no answer, which fails closed and withdraws a grant that may have
//! landed (HS2-Q9HWQC), exactly as a v1 run with no result line does.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use hotsheet_plugin_host::manifest::{
    PACKAGED_CLAIM_BACKEND_ID, installed_claim_backend_root, packaged_claim_backend_dir,
};
use hotsheet_plugin_host::{HostConfig, PluginHost};

use super::exchange::{Context, Exchange, NoAnswer, OneShot, Operation, Reply};
use super::supervised::Supervised;

/// The packaged `claim-backends` bridge and the supervisor that runs it.
#[derive(Clone)]
pub struct ClaimBackendRoute {
    host: Arc<PluginHost>,
    dir: PathBuf,
    /// Set when the route owns its supervisor (a backend built for one command): the last
    /// clone to drop stops the bridge.
    _owner: Option<Arc<OwnedHost>>,
}

struct OwnedHost(Arc<PluginHost>);

impl Drop for OwnedHost {
    fn drop(&mut self) {
        self.0.shutdown_all();
    }
}

impl std::fmt::Debug for ClaimBackendRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaimBackendRoute")
            .field("dir", &self.dir)
            .field("owned", &self._owner.is_some())
            .finish_non_exhaustive()
    }
}

impl ClaimBackendRoute {
    /// The package in `root` (a directory holding `claim-backends/`) on `host`, a
    /// supervisor shared with other callers. Registering grants no trust.
    pub fn shared(host: Arc<PluginHost>, root: &Path) -> Result<Self, String> {
        let dir = packaged_claim_backend_dir(root)?;
        host.register(&dir)?;
        Ok(Self {
            host,
            dir,
            _owner: None,
        })
    }

    /// The package staged beside the running executable
    /// (`share/hotsheet2/claim-backends`), on a supervisor of this route's own that stops
    /// when the last clone drops. `None` when the install has no package; a package that
    /// is present but not approved still routes nothing.
    pub fn beside_executable(home: &Path) -> Option<Self> {
        let executable = std::env::current_exe().ok()?;
        let root = installed_claim_backend_root(&executable)?;
        let host_name = executable
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("hotsheet")
            .to_owned();
        Self::owned(
            HostConfig::new(home.to_path_buf(), &host_name, env!("CARGO_PKG_VERSION")),
            &root,
        )
        .map_err(|why| tracing::debug!(%why, "packaged claim backends are not usable"))
        .ok()
    }

    /// The package in `root` on a new supervisor built from `config`, owned by the route.
    pub fn owned(config: HostConfig, root: &Path) -> Result<Self, String> {
        let host = PluginHost::new(config);
        let route = Self::shared(Arc::clone(&host), root)?;
        Ok(Self {
            _owner: Some(Arc::new(OwnedHost(host))),
            ..route
        })
    }

    /// The supervisor that runs the package.
    pub fn host(&self) -> &Arc<PluginHost> {
        &self.host
    }

    /// The registration id of the package on [`Self::host`].
    pub fn plugin_id(&self) -> &'static str {
        PACKAGED_CLAIM_BACKEND_ID
    }

    /// Whether the next operation runs through the bridge, or why it stays in process. The
    /// package is re-registered from its packaged directory each time, so a separately
    /// installed plugin of the same id never stands in for it (an unchanged registration
    /// keeps its process); its current bytes must match the machine approval, and the
    /// bridge must complete its handshake. Nothing is sent here, so a refusal leaves the
    /// in-process run free to serve the operation.
    pub fn admit(&self) -> Result<(), String> {
        let root = self
            .dir
            .parent()
            .ok_or("the packaged claim_backend directory has no parent")?;
        packaged_claim_backend_dir(root)?;
        self.host.register(&self.dir)?;
        self.host
            .check_trust(PACKAGED_CLAIM_BACKEND_ID)
            .map_err(|error| error.to_string())?;
        self.host
            .start(PACKAGED_CLAIM_BACKEND_ID)
            .map(|_| ())
            .map_err(|error| format!("the claim-backends bridge did not start: {error}"))
    }
}

/// A process's lifetime routes, by canonical machine home. Held weakly: the server owns its
/// supervisor, and a route whose server is gone is never used.
type Lifetime = Vec<(PathBuf, Weak<PluginHost>, PathBuf)>;

fn lifetime() -> &'static Mutex<Lifetime> {
    static ROUTES: std::sync::OnceLock<Mutex<Lifetime>> = std::sync::OnceLock::new();
    ROUTES.get_or_init(Mutex::default)
}

fn home_key(home: &Path) -> PathBuf {
    hotsheet_sync::paths::canonicalize(home).unwrap_or_else(|_| home.to_path_buf())
}

/// HS2-EPAEFN: make `route` (on a supervisor the caller keeps alive, such as the server's
/// lifetime supervisor) the route of every external backend built for `home` in this
/// process, instead of one supervisor per backend. Replaces an earlier one for `home`.
pub fn install_lifetime_route(home: &Path, route: &ClaimBackendRoute) {
    let key = home_key(home);
    let mut routes = lifetime().lock().unwrap_or_else(PoisonError::into_inner);
    routes.retain(|(home, host, _)| *home != key && host.strong_count() > 0);
    routes.push((key, Arc::downgrade(&route.host), route.dir.clone()));
}

fn lifetime_route(home: &Path) -> Option<ClaimBackendRoute> {
    let key = home_key(home);
    let routes = lifetime().lock().unwrap_or_else(PoisonError::into_inner);
    routes
        .iter()
        .find(|(home, ..)| *home == key)
        .and_then(|(_, host, dir)| {
            Some(ClaimBackendRoute {
                host: host.upgrade()?,
                dir: dir.clone(),
                _owner: None,
            })
        })
}

/// The route an external backend built for `home` uses: the lifetime route installed for
/// `home`, else the package staged beside this executable on a supervisor of the
/// backend's own, else none (every operation in process).
pub fn route_for(home: &Path) -> Option<ClaimBackendRoute> {
    lifetime_route(home).or_else(|| ClaimBackendRoute::beside_executable(home))
}

/// An operation through the admitted bridge, else the in-process v1 run.
pub(crate) struct Routed {
    pub(crate) native: OneShot,
    pub(crate) supervised: Supervised,
    pub(crate) route: ClaimBackendRoute,
}

impl Exchange for Routed {
    fn exchange(&self, context: &Context<'_>, operation: Operation<'_>) -> Result<Reply, NoAnswer> {
        match self.route.admit() {
            Ok(()) => self.supervised.exchange(context, operation),
            Err(why) => {
                tracing::debug!(
                    plugin = %context.backend,
                    op = operation.op,
                    %why,
                    "running the claim plugin in process, not through the packaged bridge"
                );
                self.native.exchange(context, operation)
            }
        }
    }
}

/// HS2-SC7B2V: the lifetime supervisor installed for `home` (the server's), on which an
/// approved third-party `claim_backend` package runs; `None` in a CLI or MCP process.
pub(crate) fn lifetime_host(home: &Path) -> Option<Arc<PluginHost>> {
    lifetime_route(home).map(|route| route.host)
}
