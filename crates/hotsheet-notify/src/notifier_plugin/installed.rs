//! Third-party notifier packages (HS2-V9TA0W): code-bearing packages under
//! `${HOTSHEET_HOME}/plugins/<id>/` that declare the `notifier` capability.
//!
//! This mirrors the installed ticket sources (`hotsheet_extsync::InstalledTicketSources`,
//! HS2-WTHN4K, HS2-GGZB37). Discovery grants nothing. A package is loaded only when:
//!
//! - it sits at its canonical `plugins/<id>` path, holds real files only, and its manifest
//!   declares `notifier` and names a program inside the package;
//! - its id is not the packaged first-party `notifiers` id, which the route owns;
//! - its current bytes match the machine approval (docs/38 §38.7).
//!
//! It is then registered pinned to the approved digest under its own key
//! ([`hotsheet_plugin_host::installed_package_key`]), so it can neither replace nor be
//! replaced by a packaged, management or ticket-source registration of the same id. Its
//! notifiers come from `notifier.Describe`. Every delivery re-checks the approval first:
//! a package changed or revoked since loading fails the delivery permanently and never
//! runs. A package that cannot load is a `load_errors` entry that hides no other notifier.
//!
//! The package approval is the only consent a package notifier needs. It reports no
//! channel content digest, so the per-channel `plugin_digest` approval of legacy notifiers
//! (HS2-208RB1) does not apply to it (docs/32 §32.6.2).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hotsheet_plugin_host::manifest::{PACKAGED_NOTIFIER_ID, is_valid_plugin_id};
use hotsheet_plugin_host::{CodePluginManifest, HostConfig, PluginHost, TrustStore, code_plugin};
use hotsheet_plugin_protocol::notifier::CAPABILITY;

use super::client::{PluginNotifier, describe_registered};
use crate::capability::{NotifierDescriptor, NotifierSource};
use crate::notifier::{DeliveryError, Notifier};
use crate::render::Rendered;
use crate::settings::Resolved;

/// The machine's installed notifier packages and the supervisor that runs them.
#[derive(Clone)]
pub struct InstalledNotifiers {
    home: PathBuf,
    host: Arc<PluginHost>,
    /// Whether [`Self::host`] is shared with other callers (the server's lifetime
    /// supervisor). Only a shared host has stale revisions to retire.
    shared: bool,
    /// Set when this value owns its supervisor (a CLI command's): the last clone, including
    /// every loaded notifier, stops the package processes when it drops.
    _owner: Option<Arc<OwnedHost>>,
}

struct OwnedHost(Arc<PluginHost>);

impl Drop for OwnedHost {
    fn drop(&mut self) {
        self.0.shutdown_all();
    }
}

impl std::fmt::Debug for InstalledNotifiers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstalledNotifiers")
            .field("home", &self.home)
            .field("shared", &self.shared)
            .finish_non_exhaustive()
    }
}

impl InstalledNotifiers {
    /// Packages in `home`'s plugin directory, run on `host`, a supervisor shared with other
    /// callers (the server's lifetime supervisor).
    pub fn shared(host: Arc<PluginHost>, home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            host,
            shared: true,
            _owner: None,
        }
    }

    /// Packages in `home`'s plugin directory, run on a supervisor of their own that stops
    /// when the last clone and loaded notifier drops. Nothing starts until a load.
    pub fn owned(home: &Path) -> Self {
        let host_name = std::env::current_exe()
            .ok()
            .and_then(|path| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "hotsheet".to_owned());
        Self::owned_with(HostConfig::new(
            home.to_path_buf(),
            &host_name,
            env!("CARGO_PKG_VERSION"),
        ))
    }

    /// [`Self::owned`] with an explicit supervisor configuration (tests force a transport).
    pub fn owned_with(config: HostConfig) -> Self {
        let home = config.home.clone();
        let host = PluginHost::new(config);
        Self {
            home,
            host: Arc::clone(&host),
            shared: false,
            _owner: Some(Arc::new(OwnedHost(host))),
        }
    }

    /// The supervisor that runs the packages.
    pub fn host(&self) -> &Arc<PluginHost> {
        &self.host
    }

    /// The notifiers of every admitted package, in package-id order, plus one message per
    /// package that could not load. Only approved, unchanged packages are started.
    pub fn load(&self) -> (Vec<Arc<dyn Notifier>>, Vec<String>) {
        let mut loaded: Vec<Arc<dyn Notifier>> = Vec::new();
        let mut errors = Vec::new();
        let mut admitted = Vec::new();
        let Some(root) = hotsheet_sync::paths::canonicalize(&self.home)
            .ok()
            .map(|home| home.join("plugins"))
        else {
            return (loaded, errors);
        };
        for entry in code_plugin::installed(&root) {
            // A manifest that does not parse declares nothing; `plugin list` reports it.
            let Ok(manifest) = entry.manifest else {
                continue;
            };
            if !manifest.capabilities.iter().any(|c| c == CAPABILITY)
                || manifest.id == PACKAGED_NOTIFIER_ID
            {
                continue;
            }
            match self.admit(&root, &entry.dir, &manifest) {
                Ok((key, notifiers)) => {
                    admitted.push(key);
                    loaded.extend(notifiers);
                }
                Err(why) => errors.push(format!("notifier package '{}': {why}", manifest.id)),
            }
        }
        if self.shared {
            // A revision whose approval moved on, or whose package left, keeps no process.
            for key in self.host.installed_package_keys(CAPABILITY) {
                if !admitted.contains(&key) {
                    self.host.retire(&key);
                }
            }
        }
        (loaded, errors)
    }

    /// Register `dir` pinned to its approval and describe it; nothing is delivered here.
    fn admit(
        &self,
        root: &Path,
        dir: &Path,
        manifest: &CodePluginManifest,
    ) -> Result<(String, Vec<Arc<dyn Notifier>>), String> {
        let id = &manifest.id;
        if !is_valid_plugin_id(id) {
            return Err("invalid package id".to_owned());
        }
        let expected = root.join(id);
        if hotsheet_sync::paths::canonicalize(dir).ok().as_ref() != Some(&expected) {
            return Err(format!(
                "the package must be installed at plugins/{id} (use `hotsheet-cli plugin install`)"
            ));
        }
        code_plugin::validate_package_files(dir).map_err(|error| error.to_string())?;
        manifest.resolve_program(dir)?;
        let approval = TrustStore::new(&self.home)
            .approval(id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| {
                format!(
                    "the package is not approved on this machine; review it, then run \
                     `hotsheet-cli plugin trust {id}`"
                )
            })?;
        let key = self
            .host
            .register_installed_package(dir, &approval.digest, CAPABILITY)?;
        if let Err(error) = self.host.check_trust(&key) {
            self.host.retire(&key);
            return Err(error.to_string());
        }
        let source = NotifierSource::External {
            dir: dir.display().to_string(),
        };
        let described = describe_registered(&self.host, &key, id, &source)
            .map_err(|error| format!("notifier.Describe: {}", error.message))?;
        if described.is_empty() {
            return Err("notifier.Describe listed no notifiers".to_owned());
        }
        let notifiers = described
            .into_iter()
            .map(|inner| {
                Arc::new(InstalledNotifier {
                    inner,
                    host: Arc::clone(&self.host),
                    key: key.clone(),
                    _owner: self._owner.clone(),
                }) as Arc<dyn Notifier>
            })
            .collect();
        Ok((key, notifiers))
    }
}

/// One notifier of an admitted installed package (HS2-V9TA0W).
struct InstalledNotifier {
    inner: PluginNotifier,
    host: Arc<PluginHost>,
    key: String,
    _owner: Option<Arc<OwnedHost>>,
}

impl Notifier for InstalledNotifier {
    fn descriptor(&self) -> &NotifierDescriptor {
        self.inner.descriptor()
    }

    fn deliver(
        &self,
        channel: &str,
        rendered: &Rendered,
        settings: &Resolved,
    ) -> Result<Option<String>, DeliveryError> {
        // The approval is re-checked before every delivery, as the installed ticket sources
        // re-check before every read: a running process of a package edited or revoked since
        // loading is stopped, never sent the request.
        if let Err(error) = self.host.check_trust(&self.key) {
            self.host.stop(&self.key);
            return Err(DeliveryError::permanent(format!(
                "notifier package '{}': {error}",
                self.inner.package()
            )));
        }
        self.inner.deliver(channel, rendered, settings)
    }

    /// No channel-level approval: the package approval is the consent (module docs).
    fn content_digest(&self) -> Option<Result<String, String>> {
        None
    }
}
