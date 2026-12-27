//! HS2-V9TA0W: third-party `notifier` packages in `${HOTSHEET_HOME}/plugins/<id>/` load into
//! the registry only under the machine digest approval (docs/38 §38.7), mirroring the
//! installed ticket sources. The package is the SDK sample `hs-example-notifier`, a real
//! child process over JSON-RPC and protobuf. Covered: approved delivery, unapproved,
//! changed after approval (at load and between load and delivery), a missing executable,
//! malicious manifests (misplaced id, symbolic link, the reserved packaged id), id
//! collisions with built-ins and legacy directories, and revision retirement on a shared
//! supervisor. Synthetic data only.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hotsheet_notify::capability::NotifierSource;
use hotsheet_notify::message::{EventKind, Message};
use hotsheet_notify::notifier_plugin::{InstalledNotifiers, NotifierRoute};
use hotsheet_notify::render::render;
use hotsheet_notify::settings::Resolved;
use hotsheet_notify::{Notifier, Registry};
use hotsheet_plugin_host::{HostConfig, PLUGIN_DATA_DIR, PluginHost, TrustStore};
use hotsheet_plugin_protocol::Transport as Wire;
use serde_json::json;

const ID: &str = "example-notifier";
const NOTIFIER: &str = "example-log";
const WIRES: [Wire; 2] = [Wire::Json, Wire::Protobuf];

struct Home {
    _temp: tempfile::TempDir,
    home: PathBuf,
}

impl Home {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp home");
        let home = hotsheet_sync::paths::canonicalize(temp.path()).expect("canonical home");
        Self { _temp: temp, home }
    }

    fn plugins(&self) -> PathBuf {
        self.home.join("plugins")
    }

    /// The SDK sample installed as `plugins/<dir>` with manifest id `id`.
    fn package(&self, dir: &str, id: &str) -> PathBuf {
        let package = self.plugins().join(dir);
        std::fs::create_dir_all(&package).expect("package dir");
        let exe = workspace_bin::path("hs-example-notifier");
        let name = exe.file_name().expect("exe name").to_owned();
        std::fs::copy(&exe, package.join(&name)).expect("stage the sample");
        let manifest = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../hotsheet-ticket-source-sdk/example/notifier/manifest.toml"),
        )
        .expect("sample manifest")
        .replace(&format!("id = \"{ID}\""), &format!("id = \"{id}\""));
        std::fs::write(package.join("manifest.toml"), manifest).expect("manifest");
        package
    }

    fn approve(&self, id: &str, dir: &Path) {
        TrustStore::new(&self.home)
            .approve(id, dir)
            .expect("approve");
    }

    fn deliveries(&self, id: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(
            self.home
                .join(PLUGIN_DATA_DIR)
                .join(id)
                .join("deliveries.jsonl"),
        )
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("record"))
        .collect()
    }

    fn ran(&self, id: &str) -> bool {
        self.home.join(PLUGIN_DATA_DIR).join(id).exists()
    }

    fn installed(&self, wire: Wire) -> InstalledNotifiers {
        InstalledNotifiers::owned_with(config(&self.home, wire))
    }
}

fn config(home: &Path, wire: Wire) -> HostConfig {
    let mut config = HostConfig::new(home.to_path_buf(), "hotsheet-test", "0.0.0");
    config.transports = vec![wire];
    config.default_deadline = Duration::from_secs(20);
    config
}

fn load_registry(home: &Home, installed: &InstalledNotifiers) -> Registry {
    Registry::live_installed(&home.home, None::<&NotifierRoute>, installed)
}

fn deliver(notifier: &Arc<dyn Notifier>, token: &str) -> Result<Option<String>, String> {
    let mut message = Message::new(EventKind::Test, "HS2-AAAAAA synthetic");
    message.body = "Synthetic **body**.".into();
    let rendered = render(&message, &notifier.descriptor().capabilities);
    let settings = Resolved(
        serde_json::from_value(json!({ "token": token, "fail": "none" })).expect("settings"),
    );
    notifier
        .deliver("team", &rendered, &settings)
        .map_err(|error| error.message)
}

fn ids(registry: &Registry) -> Vec<String> {
    registry.descriptors().into_iter().map(|d| d.id).collect()
}

#[test]
fn hs2_v9ta0w_an_approved_package_delivers_over_both_transports() {
    for wire in WIRES {
        let home = Home::new();
        let dir = home.package(ID, ID);
        home.approve(ID, &dir);
        let installed = home.installed(wire);
        let registry = load_registry(&home, &installed);
        assert_eq!(ids(&registry), [NOTIFIER], "{wire:?}");
        assert!(
            registry.load_errors.is_empty(),
            "{:?}",
            registry.load_errors
        );
        let notifier = registry.get(NOTIFIER).expect("package notifier");
        let descriptor = notifier.descriptor();
        assert_eq!(
            descriptor.source,
            NotifierSource::External {
                dir: dir.display().to_string()
            }
        );
        assert!(
            notifier.content_digest().is_none(),
            "the package approval is the consent; channels record no digest"
        );
        assert_eq!(
            deliver(notifier, "synthetic-token"),
            Ok(Some("example-1".into()))
        );
        let records = home.deliveries(ID);
        assert_eq!(records.len(), 1, "{wire:?}");
        let record = &records[0];
        assert_eq!(record["notifier"], NOTIFIER);
        assert_eq!(record["channel"], "team");
        assert_eq!(record["event"], "test");
        assert_eq!(record["token_set"], true);
        assert_eq!(record["transport"], wire.name());
        assert!(
            !std::fs::read_to_string(
                home.home
                    .join(PLUGIN_DATA_DIR)
                    .join(ID)
                    .join("deliveries.jsonl")
            )
            .unwrap()
            .contains("synthetic-token"),
            "the sample never persists the token"
        );
    }
}

#[test]
fn hs2_v9ta0w_an_unapproved_package_never_starts() {
    let home = Home::new();
    home.package(ID, ID);
    let installed = home.installed(Wire::Json);
    let registry = load_registry(&home, &installed);
    assert!(ids(&registry).is_empty());
    assert_eq!(registry.load_errors.len(), 1, "{:?}", registry.load_errors);
    assert!(
        registry.load_errors[0].contains("not approved")
            && registry.load_errors[0].contains(&format!("hotsheet-cli plugin trust {ID}")),
        "{:?}",
        registry.load_errors
    );
    assert!(!home.ran(ID), "an unapproved package never runs");
    assert!(
        installed
            .host()
            .installed_package_keys("notifier")
            .is_empty()
    );
}

#[test]
fn hs2_v9ta0w_a_package_changed_after_approval_is_refused() {
    // Changed before the registry loads: not listed, never started.
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(ID, &dir);
    std::fs::write(dir.join("extra.txt"), "added after approval").expect("edit");
    let installed = home.installed(Wire::Json);
    let registry = load_registry(&home, &installed);
    assert!(ids(&registry).is_empty());
    assert!(
        registry.load_errors[0].contains("changed since it was trusted"),
        "{:?}",
        registry.load_errors
    );
    assert!(!home.ran(ID));

    // Changed between loading and delivery: the running process is not sent the request.
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(ID, &dir);
    let installed = home.installed(Wire::Json);
    let registry = load_registry(&home, &installed);
    let notifier = registry.get(NOTIFIER).expect("loaded");
    std::fs::write(dir.join("extra.txt"), "added after loading").expect("edit");
    let refused = deliver(notifier, "synthetic-token").expect_err("refused");
    assert!(
        refused.contains("changed since it was trusted") && refused.contains(ID),
        "{refused}"
    );
    assert!(home.deliveries(ID).is_empty(), "nothing was delivered");

    // Re-approval admits the new bytes again.
    home.approve(ID, &dir);
    let registry = Registry::live_installed(&home.home, None, &installed);
    let notifier = registry.get(NOTIFIER).expect("re-approved");
    assert_eq!(
        deliver(notifier, "synthetic-token"),
        Ok(Some("example-1".into()))
    );
}

#[test]
fn hs2_v9ta0w_a_revoked_approval_refuses_delivery() {
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(ID, &dir);
    let installed = home.installed(Wire::Protobuf);
    let registry = load_registry(&home, &installed);
    let notifier = registry.get(NOTIFIER).expect("loaded");
    assert!(TrustStore::new(&home.home).revoke(ID).expect("revoke"));
    let refused = deliver(notifier, "synthetic-token").expect_err("refused");
    assert!(refused.contains("not trusted"), "{refused}");
    assert!(home.deliveries(ID).is_empty());
}

#[test]
fn hs2_v9ta0w_a_broken_package_hides_no_other_notifier() {
    let home = Home::new();
    let good = home.package(ID, ID);
    home.approve(ID, &good);
    let broken = home.package("broken-notifier", "broken-notifier");
    home.approve("broken-notifier", &broken);
    for entry in std::fs::read_dir(&broken).expect("read") {
        let path = entry.expect("entry").path();
        if path.file_name().is_some_and(|name| name != "manifest.toml") {
            std::fs::remove_file(path).expect("remove the executable");
        }
    }
    let installed = home.installed(Wire::Json);
    let registry = load_registry(&home, &installed);
    assert_eq!(ids(&registry), [NOTIFIER]);
    assert_eq!(registry.load_errors.len(), 1, "{:?}", registry.load_errors);
    assert!(
        registry.load_errors[0].starts_with("notifier package 'broken-notifier'"),
        "{:?}",
        registry.load_errors
    );
}

#[test]
fn hs2_v9ta0w_malicious_manifests_are_refused() {
    // A package whose manifest id names another directory's package: the manifest does not
    // load (`plugin list` reports it), so it declares nothing and never runs, even with an
    // approval recorded for the id it claims.
    let home = Home::new();
    let dir = home.package("innocent", ID);
    home.approve(ID, &dir);
    let installed = home.installed(Wire::Json);
    let registry = load_registry(&home, &installed);
    assert!(ids(&registry).is_empty());
    assert!(!home.ran(ID));
    assert!(
        installed
            .host()
            .installed_package_keys("notifier")
            .is_empty()
    );

    // A package holding a symbolic link.
    #[cfg(unix)]
    {
        let home = Home::new();
        let dir = home.package(ID, ID);
        std::os::unix::fs::symlink("/etc/hosts", dir.join("linked")).expect("symlink");
        let installed = home.installed(Wire::Json);
        let registry = load_registry(&home, &installed);
        assert!(ids(&registry).is_empty());
        assert!(
            registry.load_errors[0].contains("symbolic link"),
            "{:?}",
            registry.load_errors
        );
    }

    // The packaged first-party id is the route's, never a third-party package's.
    let home = Home::new();
    let dir = home.package("notifiers", "notifiers");
    home.approve("notifiers", &dir);
    let installed = home.installed(Wire::Json);
    let registry = load_registry(&home, &installed);
    assert!(ids(&registry).is_empty());
    assert!(
        registry.load_errors.is_empty(),
        "{:?}",
        registry.load_errors
    );
    assert!(!home.ran("notifiers"));
}

/// A legacy one-shot directory claiming the package's notifier id.
fn legacy(home: &Home, id: &str) {
    let dir = Registry::plugins_dir(&home.home).join("legacy");
    std::fs::create_dir_all(&dir).expect("legacy dir");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"{id}\"\ndisplay_name = \"Legacy\"\ncommand = [\"x\"]\n[capabilities]\nformats=[\"plain\"]\nmax_body_bytes = 10\n"
        ),
    )
    .expect("legacy manifest");
}

#[test]
fn hs2_v9ta0w_a_package_wins_over_a_legacy_directory_of_the_same_id() {
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(ID, &dir);
    legacy(&home, NOTIFIER);
    let installed = home.installed(Wire::Json);
    let registry = load_registry(&home, &installed);
    assert_eq!(ids(&registry), [NOTIFIER]);
    assert!(matches!(
        &registry.get(NOTIFIER).unwrap().descriptor().source,
        NotifierSource::External { dir: shown } if shown == &dir.display().to_string()
    ));
    assert!(
        registry.load_errors[0].contains("already provided"),
        "{:?}",
        registry.load_errors
    );
}

#[test]
fn hs2_v9ta0w_built_in_ids_win_over_a_package() {
    fn fake() -> Arc<dyn Notifier> {
        Arc::new(hotsheet_notify::testing::PushNotifier::with_transport(
            Arc::new(hotsheet_notify::testing::FakeHttp::replying(200, "{}")),
        ))
    }
    // Nextest runs each test in its own process, so this registration reaches no other.
    hotsheet_notify::registry::register_builtin("push", fake);
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(ID, &dir);
    let installed = home.installed(Wire::Json);
    let builtins = load_registry(&home, &installed);
    assert_eq!(ids(&builtins), ["push", NOTIFIER]);
    assert!(matches!(
        builtins.get("push").unwrap().descriptor().source,
        NotifierSource::BuiltIn
    ));
}

#[test]
fn hs2_v9ta0w_a_shared_supervisor_retires_superseded_revisions() {
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(ID, &dir);
    let host = PluginHost::new(config(&home.home, Wire::Json));
    let installed = InstalledNotifiers::shared(Arc::clone(&host), &home.home);
    let first = installed.load();
    assert_eq!(first.0.len(), 1);
    let keys = host.installed_package_keys("notifier");
    assert_eq!(keys.len(), 1);
    // Neither the packaged nor a management registration of the same id is replaced, and
    // checkout-attached ticket-source bookkeeping never sees the notifier revision.
    assert!(host.manifest(ID).is_none());
    assert!(host.installed_ticket_source_keys().is_empty());
    let digest = TrustStore::new(&home.home)
        .approval(ID)
        .unwrap()
        .unwrap()
        .digest;
    assert_eq!(
        keys,
        [hotsheet_plugin_host::installed_package_key(
            "notifier", ID, &digest
        )]
    );
    assert_ne!(
        keys[0],
        hotsheet_plugin_host::installed_ticket_source_key(ID, &digest)
    );

    std::fs::write(dir.join("extra.txt"), "a new revision").expect("edit");
    home.approve(ID, &dir);
    let second = installed.load();
    assert_eq!(second.0.len(), 1);
    let now = host.installed_package_keys("notifier");
    assert_eq!(now.len(), 1);
    assert_ne!(now, keys, "the superseded revision was retired");

    assert!(TrustStore::new(&home.home).revoke(ID).expect("revoke"));
    let third = installed.load();
    assert!(third.0.is_empty());
    assert!(host.installed_package_keys("notifier").is_empty());
    host.shutdown_all();
}
