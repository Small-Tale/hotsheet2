//! HS2-SC7B2V: a third-party `claim_backend` package that is the backend itself, selected by
//! an `external` configuration's `package=<id>` setting. The package is the SDK sample
//! `hs-example-claim-backend`, a real child process. It passes the docs/36 §36.16
//! conformance suite over JSON-RPC and protobuf, and it runs only while its bytes match the
//! machine approval: an unapproved, changed (before the backend is built or between two
//! operations), revoked, broken, misplaced or symbolic-link package never runs, and a
//! configuration names a v1 plugin or a package, never both. Synthetic data only.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hotsheet_plugin_host::{HostConfig, PLUGIN_DATA_DIR, PluginHost, TrustStore};
use hotsheet_plugin_protocol::Transport as Wire;
use hotsheet_resource_claims::conformance::{self, Fixture};
use hotsheet_resource_claims::external::{self, SharedSecrets};
use hotsheet_resource_claims::{
    AcquireRequest, ClaimBackend, ClaimError, Guarantee, Namespace, ResourceRef, WaitMechanism,
};
use hotsheet_ticketing::claim_backends::{BackendConfiguration, BackendKind};
use hotsheet_ticketing::secrets::{SecretError, SecretStore};

const ID: &str = "example-claim-backend";

#[derive(Default)]
struct MemorySecrets(std::sync::Mutex<std::collections::BTreeMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(account.into(), secret.into());
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        Ok(self.0.lock().unwrap().remove(account).is_some())
    }
}

struct Home {
    _temp: tempfile::TempDir,
    home: PathBuf,
}

impl Home {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = hotsheet_sync::paths::canonicalize(temp.path()).unwrap();
        Self { _temp: temp, home }
    }

    /// The SDK sample installed as `plugins/<dir>` with manifest id `id`.
    fn package(&self, dir: &str, id: &str) -> PathBuf {
        let package = self.home.join("plugins").join(dir);
        std::fs::create_dir_all(&package).unwrap();
        let exe = workspace_bin::path("hs-example-claim-backend");
        std::fs::copy(&exe, package.join(exe.file_name().unwrap())).unwrap();
        let manifest = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../hotsheet-ticket-source-sdk/example/claim-backend/manifest.toml"),
        )
        .unwrap()
        .replace(&format!("id = \"{ID}\""), &format!("id = \"{id}\""));
        std::fs::write(package.join("manifest.toml"), manifest).unwrap();
        package
    }

    fn approve(&self, dir: &Path) {
        TrustStore::new(&self.home).approve(ID, dir).unwrap();
    }

    fn ran(&self) -> bool {
        self.home.join(PLUGIN_DATA_DIR).join(ID).exists()
    }

    fn host(&self, wire: Wire) -> Arc<PluginHost> {
        let mut config = HostConfig::new(self.home.clone(), "hotsheet-test", "0.0.0");
        config.transports = vec![wire];
        config.default_deadline = Duration::from_secs(20);
        PluginHost::new(config)
    }

    fn backend(&self, host: Option<Arc<PluginHost>>) -> Result<Arc<dyn ClaimBackend>, ClaimError> {
        self.backend_of(&configuration(), host)
    }

    fn backend_of(
        &self,
        configuration: &BackendConfiguration,
        host: Option<Arc<PluginHost>>,
    ) -> Result<Arc<dyn ClaimBackend>, ClaimError> {
        external::package_backend_with(
            &self.home,
            configuration,
            SharedSecrets(Arc::new(MemorySecrets::default())),
            host,
        )
    }
}

fn configuration() -> BackendConfiguration {
    let mut configuration = BackendConfiguration::new("team", BackendKind::External).unwrap();
    configuration
        .settings
        .insert(external::PACKAGE_SETTING.into(), ID.into());
    configuration
}

fn target(name: &str) -> ResourceRef {
    ResourceRef::new(Namespace::parse("pkg").unwrap(), name).unwrap()
}

fn acquire(backend: &dyn ClaimBackend, name: &str) -> Result<(), ClaimError> {
    backend
        .acquire(&target(name), &AcquireRequest::new(Duration::from_secs(60)))
        .map(|_| ())
}

#[test]
fn hs2_sc7b2v_an_approved_package_passes_conformance_over_both_transports() {
    for wire in [Wire::Json, Wire::Protobuf] {
        let home = Home::new();
        let dir = home.package(ID, ID);
        home.approve(&dir);
        let host = home.host(wire);
        let backend = home.backend(Some(Arc::clone(&host))).unwrap();
        let caps = backend.capabilities();
        assert_eq!(caps.backend, ID);
        assert_eq!(caps.guarantee, Guarantee::ExclusiveWithFencing);
        assert_eq!(caps.wait, WaitMechanism::None);
        assert_eq!(caps.max_metadata_entries, 16, "the package's own bound");
        assert_eq!(caps.max_lease_ms, 3_600_000);
        conformance::run(&Fixture {
            backend: backend.as_ref(),
            namespace: Namespace::parse(&format!("conf-{}", wire.name())).unwrap(),
            advance: &|duration| std::thread::sleep(duration),
            short_lease: Duration::from_millis(400),
        });
        assert!(
            host.installed_package_keys("claim_backend").len() == 1,
            "registered pinned, apart from the packaged bridge"
        );
        assert!(host.manifest(ID).is_none());
        host.shutdown_all();
    }
}

#[test]
fn hs2_sc7b2v_an_unapproved_package_never_runs() {
    let home = Home::new();
    home.package(ID, ID);
    let error = home.backend(None).err().unwrap().to_string();
    assert!(
        error.contains("not approved")
            && error.contains(&format!("hotsheet-cli plugin trust {ID}")),
        "{error}"
    );
    assert!(!home.ran());
}

#[test]
fn hs2_sc7b2v_a_changed_or_revoked_package_is_refused() {
    // Changed before the backend is built.
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(&dir);
    std::fs::write(dir.join("extra.txt"), "added after approval").unwrap();
    let error = home.backend(None).err().unwrap().to_string();
    assert!(error.contains("changed since it was trusted"), "{error}");
    assert!(!home.ran());

    // Changed between two operations: the second never reaches the running process.
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(&dir);
    let backend = home.backend(None).unwrap();
    acquire(backend.as_ref(), "a").unwrap();
    std::fs::write(dir.join("extra.txt"), "added after the first operation").unwrap();
    let error = acquire(backend.as_ref(), "b").unwrap_err();
    assert_eq!(error.code(), "unsupported", "{error}");
    assert!(
        error.to_string().contains("changed since it was trusted"),
        "{error}"
    );
    let state = std::fs::read_to_string(
        home.home
            .join(PLUGIN_DATA_DIR)
            .join(ID)
            .join("claims-team.json"),
    )
    .unwrap();
    assert!(
        state.contains("pkg/a") && !state.contains("pkg/b"),
        "{state}"
    );

    // Revoked.
    home.approve(&dir);
    let backend = home.backend(None).unwrap();
    assert!(TrustStore::new(&home.home).revoke(ID).unwrap());
    let error = acquire(backend.as_ref(), "c").unwrap_err().to_string();
    assert!(error.contains("not trusted"), "{error}");
}

#[test]
fn hs2_sc7b2v_broken_and_malicious_packages_are_refused() {
    // A missing executable.
    let home = Home::new();
    let dir = home.package(ID, ID);
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().is_some_and(|n| n != "manifest.toml") {
            std::fs::remove_file(path).unwrap();
        }
    }
    home.approve(&dir);
    assert_eq!(home.backend(None).err().unwrap().code(), "unsupported");
    assert!(!home.ran());

    // A manifest whose id names another directory: no package at plugins/<id>.
    let home = Home::new();
    let dir = home.package("innocent", ID);
    home.approve(&dir);
    let error = home.backend(None).err().unwrap().to_string();
    assert!(error.contains(&format!("plugins/{ID}")), "{error}");
    assert!(!home.ran());

    // A symbolic link inside the package.
    #[cfg(unix)]
    {
        let home = Home::new();
        let dir = home.package(ID, ID);
        std::os::unix::fs::symlink("/etc/hosts", dir.join("linked")).unwrap();
        let error = home.backend(None).err().unwrap().to_string();
        assert!(error.contains("symbolic link"), "{error}");
        assert!(!home.ran());
    }

    // The packaged bridge's id and built-in kinds are never a third-party package.
    let home = Home::new();
    for reserved in ["claim-backends", "local"] {
        let mut configuration = configuration();
        configuration
            .settings
            .insert(external::PACKAGE_SETTING.into(), reserved.into());
        assert_eq!(
            home.backend_of(&configuration, None).err().unwrap().code(),
            "invalid",
            "{reserved}"
        );
    }
}

#[test]
fn hs2_sc7b2v_a_configuration_names_one_implementation() {
    let mut both = configuration();
    both.settings.insert("plugin".into(), ID.into());
    assert!(
        both.validate()
            .unwrap_err()
            .to_string()
            .contains("not both")
    );
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(&dir);
    let error = home.backend_of(&both, None).err().unwrap().to_string();
    assert!(error.contains("both"), "{error}");
    assert!(!home.ran());

    let mut neither = BackendConfiguration::new("team", BackendKind::External).unwrap();
    assert!(neither.validate().is_err());
    neither
        .settings
        .insert(external::PACKAGE_SETTING.into(), ID.into());
    neither.validate().unwrap();
}

#[test]
fn hs2_sc7b2v_two_backends_share_one_store_atomically() {
    // Two hosts stand for two CLI processes: the package's file lock keeps one winner.
    let home = Home::new();
    let dir = home.package(ID, ID);
    home.approve(&dir);
    let first = home.backend(None).unwrap();
    let second = home.backend(None).unwrap();
    acquire(first.as_ref(), "shared").unwrap();
    assert_eq!(
        acquire(second.as_ref(), "shared").unwrap_err().code(),
        "held_by"
    );
}
