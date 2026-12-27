//! The notifier registry: built-ins first, then approved third-party `notifier` packages
//! from `${HOTSHEET_HOME}/plugins/` (HS2-V9TA0W), then legacy external plugins from
//! `${HOTSHEET_HOME}/notifiers/`. A built-in id always wins a collision, and a package wins
//! over a legacy directory of the same id, which is the legacy format's upgrade path.
//!
//! This crate names no notifier provider (HS2-WXBD02). The first-party built-ins live in
//! `hotsheet-notifiers`, whose `install()` registers them here with [`register_builtin`].
//! The host binaries call it at startup, and so does the `hs-notifier` plugin executable.
//! A process that registers none lists only its external notifiers (HS2-PT5ZYX).

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use hotsheet_sync::RwLockExt;

use crate::capability::NotifierDescriptor;
use crate::external;
use crate::notifier::{CommandRunner, LiveRunner, Notifier};
use crate::notifier_plugin::{InstalledNotifiers, NotifierRoute, RoutedNotifier};

pub const NOTIFIERS_DIR: &str = "notifiers";

pub struct Registry {
    notifiers: Vec<Arc<dyn Notifier>>,
    /// Plugin directories that failed to load, with the reason.
    pub load_errors: Vec<String>,
}

/// Builds one built-in notifier over its live transport.
pub type BuiltinFactory = fn() -> Arc<dyn Notifier>;

static BUILTINS: RwLock<Vec<(&'static str, BuiltinFactory)>> = RwLock::new(Vec::new());

/// Make the built-in notifier `id` available to every live registry in this process, in
/// registration order. Registering an id again keeps the first.
pub fn register_builtin(id: &'static str, live: BuiltinFactory) {
    let mut builtins = BUILTINS.write_or_recover();
    if !builtins.iter().any(|(known, _)| *known == id) {
        builtins.push((id, live));
    }
}

/// The ids of the registered built-ins, in listing order.
pub fn registered_builtins() -> Vec<&'static str> {
    BUILTINS
        .read_or_recover()
        .iter()
        .map(|(id, _)| *id)
        .collect()
}

/// Every registered built-in over its live transport, in listing order.
fn live_builtins() -> Vec<Arc<dyn Notifier>> {
    BUILTINS
        .read_or_recover()
        .iter()
        .map(|(_, live)| live())
        .collect()
}

/// The live built-ins, each delivering through `route` while it admits them (HS2-4JVJEV).
fn routed_builtins(route: Option<&NotifierRoute>) -> Vec<Arc<dyn Notifier>> {
    let builtins = live_builtins();
    match route {
        None => builtins,
        Some(route) => builtins
            .into_iter()
            .map(|native| Arc::new(RoutedNotifier::new(native, route.clone())) as Arc<dyn Notifier>)
            .collect(),
    }
}

impl Registry {
    /// Live built-ins, approved installed packages and external plugins under
    /// `home/notifiers`. The built-ins deliver through the approved `notifiers` package
    /// staged beside this executable, on this registry's own supervisor, and in process
    /// otherwise (HS2-4JVJEV). Installed packages run on another supervisor of this
    /// registry's own (HS2-V9TA0W).
    pub fn live(home: &Path) -> Registry {
        Registry::live_routed(home, NotifierRoute::beside_executable(home).as_ref())
    }

    /// [`Registry::live`] with the packaged route a caller supplies; `None` delivers every
    /// built-in in process (HS2-4JVJEV). Installed packages run on a supervisor of this
    /// registry's own.
    pub fn live_routed(home: &Path, route: Option<&NotifierRoute>) -> Registry {
        Registry::live_installed(home, route, &InstalledNotifiers::owned(home))
    }

    /// [`Registry::live_routed`] with the installed packages of `installed`, such as those
    /// on the server's lifetime supervisor (HS2-V9TA0W).
    pub fn live_installed(
        home: &Path,
        route: Option<&NotifierRoute>,
        installed: &InstalledNotifiers,
    ) -> Registry {
        Registry::assemble(
            routed_builtins(route),
            Some(installed),
            Some(&Registry::plugins_dir(home)),
            Arc::new(LiveRunner),
        )
    }

    /// Live built-ins only (for validation where plugins are irrelevant).
    pub fn builtin_only() -> Registry {
        Registry::with_builtins(live_builtins(), None, Arc::new(LiveRunner))
    }

    /// The given notifiers plus external plugins from `plugins_dir`, run by `runner`.
    pub fn with_builtins(
        builtins: Vec<Arc<dyn Notifier>>,
        plugins_dir: Option<&Path>,
        runner: Arc<dyn CommandRunner>,
    ) -> Registry {
        Registry::assemble(builtins, None, plugins_dir, runner)
    }

    fn assemble(
        builtins: Vec<Arc<dyn Notifier>>,
        installed: Option<&InstalledNotifiers>,
        plugins_dir: Option<&Path>,
        runner: Arc<dyn CommandRunner>,
    ) -> Registry {
        let mut notifiers = builtins;
        let mut load_errors = Vec::new();
        if let Some(installed) = installed {
            let (loaded, errors) = installed.load();
            load_errors.extend(errors);
            for notifier in loaded {
                let id = notifier.descriptor().id.clone();
                if notifiers.iter().any(|n| n.descriptor().id == id) {
                    load_errors.push(format!(
                        "notifier '{id}' is already provided; the package's notifier was ignored"
                    ));
                } else {
                    notifiers.push(notifier);
                }
            }
        }
        if let Some(dir) = plugins_dir {
            let (loaded, errors) = external::load_all(dir, runner);
            load_errors.extend(errors);
            for plugin in loaded {
                let id = plugin.descriptor().id.clone();
                if notifiers.iter().any(|n| n.descriptor().id == id) {
                    load_errors.push(format!(
                        "notifier '{id}' is already provided; the plugin was ignored"
                    ));
                } else {
                    notifiers.push(Arc::new(plugin));
                }
            }
        }
        Registry {
            notifiers,
            load_errors,
        }
    }

    pub fn plugins_dir(home: &Path) -> PathBuf {
        home.join(NOTIFIERS_DIR)
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn Notifier>> {
        self.notifiers.iter().find(|n| n.descriptor().id == id)
    }

    pub fn descriptors(&self) -> Vec<NotifierDescriptor> {
        self.notifiers
            .iter()
            .map(|n| n.descriptor().clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeHttp, PushNotifier, RecordingRunner, push_descriptor};

    fn push() -> Arc<dyn Notifier> {
        Arc::new(PushNotifier::with_transport(Arc::new(FakeHttp::replying(
            200, "{}",
        ))))
    }

    /// An external plugin directory claiming the id `push`.
    fn push_clone(home: &Path) {
        let dir = Registry::plugins_dir(home).join("push-clone");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("manifest.toml"),
            "id = \"push\"\ndisplay_name = \"Fake\"\ncommand = [\"x\"]\n[capabilities]\nformats=[\"plain\"]\nmax_body_bytes = 10\n",
        )
        .unwrap();
    }

    #[test]
    fn builtins_are_listed_and_win_id_collisions() {
        let home = tempfile::tempdir().unwrap();
        push_clone(home.path());
        let registry = Registry::with_builtins(
            vec![push()],
            Some(&Registry::plugins_dir(home.path())),
            Arc::new(RecordingRunner::succeeding()),
        );
        let ids: Vec<_> = registry.descriptors().into_iter().map(|d| d.id).collect();
        assert_eq!(ids, ["push"]);
        assert_eq!(
            registry.get("push").unwrap().descriptor().display_name,
            push_descriptor().display_name
        );
        assert!(registry.load_errors[0].contains("already provided"));
    }

    /// HS2-PT5ZYX: live registries list exactly the registered built-ins, in registration
    /// order. A repeated registration keeps the first factory, and a registered id still
    /// wins a collision with an external plugin. Nextest runs each test in its own
    /// process, so this registration reaches no other test.
    #[test]
    fn hs2_pt5zyx_live_registries_list_the_registered_builtins() {
        register_builtin("push", push);
        register_builtin("push", || {
            unreachable!("a repeated id keeps the first factory")
        });
        assert_eq!(registered_builtins(), ["push"]);
        let home = tempfile::tempdir().unwrap();
        push_clone(home.path());
        for registry in [
            Registry::live(home.path()),
            Registry::live_routed(home.path(), None),
        ] {
            let ids: Vec<_> = registry.descriptors().into_iter().map(|d| d.id).collect();
            assert_eq!(ids, ["push"]);
            assert!(registry.load_errors[0].contains("already provided"));
        }
        let ids: Vec<_> = Registry::builtin_only()
            .descriptors()
            .into_iter()
            .map(|d| d.id)
            .collect();
        assert_eq!(ids, ["push"]);
    }
}
