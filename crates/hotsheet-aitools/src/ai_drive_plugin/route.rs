//! Route activation (HS2-FDNC72): which turns run through the packaged `ai_drive` plugin.
//!
//! A [`AiDriveRoute`] names the first-party `ai-drive` package and the supervisor that runs
//! it: the server's lifetime supervisor, or one of a CLI command's own. A turn takes the
//! route only when its tool declares the `claude-channel` or `app-server` (HS2-MP8ZRQ)
//! transport and the package is
//! runnable and matches a machine approval at that moment (docs/38 §38.7). Anything else
//! keeps the native in-process drive, so an install without an approved package behaves
//! exactly as before.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hotsheet_plugin_host::manifest::{
    PACKAGED_AI_DRIVE_ID, installed_ai_drive_root, packaged_ai_drive_dir,
};
use hotsheet_plugin_host::{HostConfig, PluginHost};
use hotsheet_plugins::Plugin;

/// The transports routed through the plugin: the Claude channel (HS2-FDNC72) and the Codex
/// app-server, whose approvals reach the host's permission bridge over `AnswerPermission`
/// (HS2-MP8ZRQ). ACP and spawn are generic host transports (docs/05 §5.5) and stay native.
const ROUTED_TRANSPORTS: &[&str] = &["claude-channel", "app-server"];

/// The packaged `ai-drive` plugin and the supervisor that runs it.
#[derive(Clone)]
pub struct AiDriveRoute {
    host: Arc<PluginHost>,
    dir: PathBuf,
    /// Set when the route owns its supervisor (a CLI command's): the last clone to drop
    /// stops the plugin process.
    _owner: Option<Arc<OwnedHost>>,
}

struct OwnedHost(Arc<PluginHost>);

impl Drop for OwnedHost {
    fn drop(&mut self) {
        self.0.shutdown_all();
    }
}

impl std::fmt::Debug for AiDriveRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiDriveRoute")
            .field("dir", &self.dir)
            .field("owned", &self._owner.is_some())
            .finish_non_exhaustive()
    }
}

impl AiDriveRoute {
    /// The package in `root` (a directory holding `ai-drive/`) on `host`, a supervisor
    /// shared with other callers. Registering grants no trust.
    pub fn shared(host: Arc<PluginHost>, root: &Path) -> Result<Self, String> {
        let dir = packaged_ai_drive_dir(root)?;
        host.register(&dir)?;
        Ok(Self {
            host,
            dir,
            _owner: None,
        })
    }

    /// The package staged beside the running executable (`share/hotsheet2/ai-drives`), on a
    /// supervisor of this route's own that stops when the last clone drops. `None` when the
    /// install has no package; a package that is present but not approved still routes
    /// nothing.
    pub fn beside_executable(home: &Path, host_name: &str, host_version: &str) -> Option<Self> {
        let root = installed_ai_drive_root(&std::env::current_exe().ok()?)?;
        Self::owned(
            HostConfig::new(home.to_path_buf(), host_name, host_version),
            &root,
        )
        .map_err(|why| tracing::debug!(%why, "packaged ai_drive is not usable"))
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
        PACKAGED_AI_DRIVE_ID
    }

    /// Whether a turn of `plugin` runs through the package now, or why it stays native.
    /// The package is re-registered from its packaged directory each time, so a separately
    /// installed plugin of the same id never stands in for it, and its current bytes must
    /// match the machine approval.
    pub fn admit(&self, plugin: &Plugin) -> Result<(), String> {
        let transport = plugin
            .manifest
            .drive
            .as_ref()
            .map(|drive| drive.transport.as_str())
            .unwrap_or_default();
        if !ROUTED_TRANSPORTS.contains(&transport) {
            return Err(format!("the {transport:?} transport is not routed"));
        }
        self.admit_package()
    }

    /// Whether the package is runnable and matches a machine approval now, the admission
    /// of every routed use: driven turns ([`Self::admit`]) and the usage readers
    /// (HS2-K6GW4E).
    pub fn admit_package(&self) -> Result<(), String> {
        let root = self
            .dir
            .parent()
            .ok_or("the packaged ai_drive directory has no parent")?;
        packaged_ai_drive_dir(root)?;
        self.host.register(&self.dir)?;
        self.host
            .check_trust(PACKAGED_AI_DRIVE_ID)
            .map_err(|error| error.to_string())
    }
}
