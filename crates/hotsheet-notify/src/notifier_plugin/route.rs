//! Route activation (HS2-4JVJEV): which deliveries run through the packaged `notifiers`
//! plugin (`hs-notifier`).
//!
//! A [`NotifierRoute`] names the first-party `notifiers` package and the supervisor that
//! runs it: the server's lifetime supervisor, or one of a CLI command's own. A built-in
//! notifier delivers through the package only when the package is runnable, matches a
//! machine approval at that moment (docs/38 §38.7) and describes that notifier. Anything
//! else keeps the native in-process notifier, so an install without an approved package
//! behaves exactly as before. The routed notifier keeps the native descriptor (source
//! `built_in`), so listings, channel validation and approvals do not change.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hotsheet_plugin_host::manifest::{
    PACKAGED_NOTIFIER_ID, installed_notifier_root, packaged_notifier_dir,
};
use hotsheet_plugin_host::{HostConfig, PluginHost};

use super::client::{PluginNotifier, describe};
use crate::capability::{NotifierDescriptor, NotifierSource};
use crate::notifier::{DeliveryError, Notifier};
use crate::render::Rendered;
use crate::settings::Resolved;

/// The packaged `notifiers` plugin and the supervisor that runs it.
#[derive(Clone)]
pub struct NotifierRoute {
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

impl std::fmt::Debug for NotifierRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotifierRoute")
            .field("dir", &self.dir)
            .field("owned", &self._owner.is_some())
            .finish_non_exhaustive()
    }
}

impl NotifierRoute {
    /// The package in `root` (a directory holding `notifiers/`) on `host`, a supervisor
    /// shared with other callers. Registering grants no trust.
    pub fn shared(host: Arc<PluginHost>, root: &Path) -> Result<Self, String> {
        let dir = packaged_notifier_dir(root)?;
        host.register(&dir)?;
        Ok(Self {
            host,
            dir,
            _owner: None,
        })
    }

    /// The package staged beside the running executable (`share/hotsheet2/notifiers`), on
    /// a supervisor of this route's own that stops when the last clone drops. `None` when
    /// the install has no package; a package that is present but not approved still
    /// routes nothing.
    pub fn beside_executable(home: &Path) -> Option<Self> {
        let executable = std::env::current_exe().ok()?;
        let root = installed_notifier_root(&executable)?;
        let host_name = executable
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("hotsheet")
            .to_owned();
        Self::owned(
            HostConfig::new(home.to_path_buf(), &host_name, env!("CARGO_PKG_VERSION")),
            &root,
        )
        .map_err(|why| tracing::debug!(%why, "packaged notifiers are not usable"))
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
        PACKAGED_NOTIFIER_ID
    }

    /// The package's notifier serving `id` now, or why delivery stays native. The package
    /// is re-registered from its packaged directory each time, so a separately installed
    /// plugin of the same id never stands in for it; its current bytes must match the
    /// machine approval, and it must answer `Describe` listing `id`. Nothing is delivered
    /// here, so a refusal leaves the native notifier free to deliver.
    pub fn admit(&self, id: &str) -> Result<PluginNotifier, String> {
        let root = self
            .dir
            .parent()
            .ok_or("the packaged notifier directory has no parent")?;
        packaged_notifier_dir(root)?;
        self.host.register(&self.dir)?;
        self.host
            .check_trust(PACKAGED_NOTIFIER_ID)
            .map_err(|error| error.to_string())?;
        describe(&self.host, PACKAGED_NOTIFIER_ID, &NotifierSource::BuiltIn)
            .map_err(|error| format!("notifier.Describe: {}", error.message))?
            .into_iter()
            .find(|notifier| notifier.descriptor().id == id)
            .ok_or_else(|| format!("the packaged notifiers do not serve {id:?}"))
    }
}

/// A built-in notifier that delivers through an admitted [`NotifierRoute`], else in
/// process (HS2-4JVJEV). It is the native notifier to everything but delivery.
pub struct RoutedNotifier {
    native: Arc<dyn Notifier>,
    route: NotifierRoute,
}

impl RoutedNotifier {
    pub fn new(native: Arc<dyn Notifier>, route: NotifierRoute) -> RoutedNotifier {
        RoutedNotifier { native, route }
    }
}

impl Notifier for RoutedNotifier {
    fn descriptor(&self) -> &NotifierDescriptor {
        self.native.descriptor()
    }

    fn deliver(
        &self,
        channel: &str,
        rendered: &Rendered,
        settings: &Resolved,
    ) -> Result<Option<String>, DeliveryError> {
        let id = &self.native.descriptor().id;
        match self.route.admit(id) {
            Ok(plugin) => plugin.deliver(channel, rendered, settings),
            Err(why) => {
                tracing::debug!(notifier = %id, %why, "delivering natively, not through the packaged notifiers");
                self.native.deliver(channel, rendered, settings)
            }
        }
    }

    fn content_digest(&self) -> Option<Result<String, String>> {
        self.native.content_digest()
    }
}
