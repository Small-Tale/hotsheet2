//! HS2-67SP63: pending-operation fence and explicit recovery. Synthetic stores, the owner's
//! publication fault seam and an owned child process in a private home only: no native
//! keychain, real credential, provider network or customer content.

use super::*;
use crate::secrets::metadata::{ACCOUNT_DIRECTORY, StoredKeyMetadata};
use crate::secrets::{
    ChangeFailure, KeyRecovery, KeyRecoveryOutcome, KeyRegistry, SecretStore,
    key_metadata_cache_observation,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
enum Fault {
    /// The backend changes the value, then reports a failure (lost acknowledgement).
    AfterEffect,
    /// The backend refuses before any value-changing effect and says so.
    BeforeEffect,
}

#[derive(Clone, Default)]
struct Synthetic {
    values: Arc<Mutex<BTreeMap<String, String>>>,
    calls: Arc<Mutex<Vec<&'static str>>>,
    fault: Arc<Mutex<Option<Fault>>>,
}
impl Synthetic {
    fn fail_next(&self, fault: Fault) {
        *self.fault.lock().unwrap() = Some(fault);
    }
    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }
    fn clear_calls(&self) {
        self.calls.lock().unwrap().clear();
    }
    fn value(&self, account: &str) -> Option<String> {
        self.values.lock().unwrap().get(account).cloned()
    }
}
impl SecretStore for Synthetic {
    fn set(&self, account: &str, value: &str) -> Result<(), SecretError> {
        self.set_change(account, value)
            .map_err(|failure| failure.error)
    }
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        self.calls.lock().unwrap().push("get");
        Ok(self.value(account))
    }
    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        self.delete_change(account).map_err(|failure| failure.error)
    }
    fn set_change(&self, account: &str, value: &str) -> Result<(), ChangeFailure> {
        self.calls.lock().unwrap().push("set");
        let fault = self.fault.lock().unwrap().take();
        if let Some(Fault::BeforeEffect) = fault {
            return Err(ChangeFailure::unchanged(SecretError::Backend(
                "synthetic refusal".into(),
            )));
        }
        self.values
            .lock()
            .unwrap()
            .insert(account.into(), value.into());
        match fault {
            Some(Fault::AfterEffect) => Err(ChangeFailure::unknown(SecretError::Backend(
                "synthetic lost acknowledgement".into(),
            ))),
            _ => Ok(()),
        }
    }
    fn delete_change(&self, account: &str) -> Result<bool, ChangeFailure> {
        self.calls.lock().unwrap().push("delete");
        let fault = self.fault.lock().unwrap().take();
        if let Some(Fault::BeforeEffect) = fault {
            return Err(ChangeFailure::unchanged(SecretError::Backend(
                "synthetic refusal".into(),
            )));
        }
        let existed = self.values.lock().unwrap().remove(account).is_some();
        match fault {
            Some(Fault::AfterEffect) => Err(ChangeFailure::unknown(SecretError::Backend(
                "synthetic lost acknowledgement".into(),
            ))),
            _ => Ok(existed),
        }
    }
}

fn keys_json(home: &Path) -> Metadata {
    decode(&std::fs::read(home.join("keys.json")).unwrap()).unwrap()
}
fn generation(home: &Path, account: &str) -> Option<String> {
    keys_json(home)
        .get(account)
        .and_then(|row: &StoredKeyMetadata| row.credential_generation.as_str().map(str::to_owned))
}
fn pending_file(home: &Path, account: &str) -> PathBuf {
    home.join(ACCOUNT_DIRECTORY).join(pending_name(account))
}
fn fenced(result: Result<String, SecretError>, account: &str) -> bool {
    matches!(result, Err(SecretError::RecoveryRequired(name)) if name == account)
}
fn fault_next_publication(step: Step) {
    PUBLISH_FAULT.with(|fault| fault.set(Some(step)));
}

#[test]
fn hs2_67sp63_owner_and_lock_free_readers_share_the_account_directory() {
    let home = tempfile::tempdir().unwrap();
    let owner = Owner::prepare(home.path()).unwrap();
    assert!(owner.accounts.ends_with(ACCOUNT_DIRECTORY));
    let account = owner.account("synthetic").unwrap();
    assert_eq!(
        account.pending,
        owner.accounts.join(pending_name("synthetic"))
    );
    assert!(matches!(owner.pending(&account).unwrap(), Pending::None));
}

#[test]
fn hs2_67sp63_healthy_path_backend_calls_and_files_are_unchanged() {
    // Measurement: one backend call per set/get/delete, as before the fence existed.
    let home = tempfile::tempdir().unwrap();
    let store = Synthetic::default();
    let keys = KeyRegistry::new(home.path(), store.clone());
    keys.set("synthetic", "one").unwrap();
    for _ in 0..3 {
        assert_eq!(keys.get("synthetic").unwrap(), "one");
    }
    assert!(keys.delete("synthetic").unwrap());
    assert_eq!(store.calls(), ["set", "get", "get", "get", "delete"]);
    assert!(!pending_file(home.path(), "synthetic").exists());
    assert!(!keys.recovery_required("synthetic").unwrap());
    let leftovers: Vec<_> = std::fs::read_dir(home.path().join(ACCOUNT_DIRECTORY))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.ends_with(".lock"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn hs2_67sp63_unknown_backend_result_fences_reads_and_changes_until_recovery() {
    let home = tempfile::tempdir().unwrap();
    let store = Synthetic::default();
    let keys = KeyRegistry::new(home.path(), store.clone());
    keys.set("synthetic", "old").unwrap();
    keys.set("unaffected", "kept").unwrap();
    let before = std::fs::read(home.path().join("keys.json")).unwrap();
    // Already-returned boundary: a value handed out earlier is not revoked.
    let returned = keys.get("synthetic").unwrap();

    store.fail_next(Fault::AfterEffect);
    assert!(matches!(
        keys.set("synthetic", "new"),
        Err(SecretError::MetadataCommitIncomplete)
    ));
    assert_eq!(store.value("synthetic").as_deref(), Some("new"));
    assert_eq!(
        std::fs::read(home.path().join("keys.json")).unwrap(),
        before
    );
    assert!(keys.recovery_required("synthetic").unwrap());
    assert_eq!(returned, "old");

    store.clear_calls();
    assert!(fenced(keys.get("synthetic"), "synthetic"));
    assert!(fenced(keys.get_exact("synthetic"), "synthetic"));
    assert!(matches!(
        keys.set("synthetic", "later"),
        Err(SecretError::RecoveryRequired(_))
    ));
    assert!(matches!(
        keys.delete("synthetic"),
        Err(SecretError::RecoveryRequired(_))
    ));
    assert!(
        store.calls().is_empty(),
        "fence must precede every backend call"
    );

    // An unaffected account keeps working while the fence stands.
    assert_eq!(keys.get("unaffected").unwrap(), "kept");
    keys.set("unaffected", "replaced").unwrap();
    assert!(keys.delete("unaffected").unwrap());

    store.clear_calls();
    assert!(matches!(
        keys.recover("synthetic", KeyRecovery::Recorded),
        Err(SecretError::RecoverySecretRequired(name)) if name == "synthetic"
    ));
    assert!(store.calls().is_empty());
    assert!(keys.recovery_required("synthetic").unwrap());

    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Reenter("reentered"))
            .unwrap(),
        KeyRecoveryOutcome::Recovered
    );
    assert_eq!(store.calls(), ["set"]);
    assert!(!keys.recovery_required("synthetic").unwrap());
    assert_eq!(keys.get("synthetic").unwrap(), "reentered");
    let published = generation(home.path(), "synthetic");
    assert!(published.is_some());

    // Repeated recovery is idempotent and writes nothing.
    store.clear_calls();
    let bytes = std::fs::read(home.path().join("keys.json")).unwrap();
    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Recorded).unwrap(),
        KeyRecoveryOutcome::NothingPending
    );
    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Reenter("ignored"))
            .unwrap(),
        KeyRecoveryOutcome::NothingPending
    );
    assert!(store.calls().is_empty());
    assert_eq!(std::fs::read(home.path().join("keys.json")).unwrap(), bytes);
    assert_eq!(keys.get("synthetic").unwrap(), "reentered");
}

#[test]
fn hs2_67sp63_conservative_default_treats_any_backend_failure_as_unknown() {
    struct Plain(Synthetic, bool);
    impl SecretStore for Plain {
        fn set(&self, account: &str, value: &str) -> Result<(), SecretError> {
            if self.1 {
                return Err(SecretError::Unavailable("synthetic offline".into()));
            }
            self.0.set(account, value)
        }
        fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
            self.0.get(account)
        }
        fn delete(&self, account: &str) -> Result<bool, SecretError> {
            if self.1 {
                return Err(SecretError::Unavailable("synthetic offline".into()));
            }
            self.0.delete(account)
        }
    }
    let home = tempfile::tempdir().unwrap();
    let store = Synthetic::default();
    KeyRegistry::new(home.path(), Plain(store.clone(), false))
        .set("synthetic", "old")
        .unwrap();
    let failing = KeyRegistry::new(home.path(), Plain(store.clone(), true));
    assert!(matches!(
        failing.delete("synthetic"),
        Err(SecretError::MetadataCommitIncomplete)
    ));
    assert!(fenced(failing.get("synthetic"), "synthetic"));
    // A pending delete needs no secret: recovery removes it again and publishes.
    let keys = KeyRegistry::new(home.path(), Plain(store.clone(), false));
    store.clear_calls();
    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Recorded).unwrap(),
        KeyRecoveryOutcome::Recovered
    );
    assert_eq!(store.calls(), ["delete"]);
    assert!(keys.list().unwrap().is_empty());
    assert!(matches!(
        keys.get("synthetic"),
        Err(SecretError::NotFound(_))
    ));
}

#[test]
fn hs2_67sp63_proven_no_effect_failure_lifts_the_fence() {
    let home = tempfile::tempdir().unwrap();
    let store = Synthetic::default();
    let keys = KeyRegistry::new(home.path(), store.clone());
    keys.set("synthetic", "old").unwrap();
    let before = std::fs::read(home.path().join("keys.json")).unwrap();
    for change in ["set", "delete"] {
        store.fail_next(Fault::BeforeEffect);
        let error = if change == "set" {
            keys.set("synthetic", "new").unwrap_err()
        } else {
            keys.delete("synthetic").unwrap_err()
        };
        assert!(
            matches!(&error, SecretError::Backend(message) if message == "synthetic refusal"),
            "{error:?}"
        );
        assert!(!keys.recovery_required("synthetic").unwrap());
        assert_eq!(keys.get("synthetic").unwrap(), "old");
        assert_eq!(
            std::fs::read(home.path().join("keys.json")).unwrap(),
            before
        );
    }
    keys.set("synthetic", "new").unwrap();
    assert_eq!(keys.get("synthetic").unwrap(), "new");
}

#[test]
fn hs2_67sp63_post_backend_pre_publication_failure_requires_reentry() {
    for step in [Step::BeforeStage, Step::Written, Step::BeforeRename] {
        let home = tempfile::tempdir().unwrap();
        let store = Synthetic::default();
        let keys = KeyRegistry::new(home.path(), store.clone());
        keys.set("synthetic", "old").unwrap();
        let old_generation = generation(home.path(), "synthetic");
        fault_next_publication(step);
        assert!(matches!(
            keys.set("synthetic", "new"),
            Err(SecretError::MetadataCommitIncomplete)
        ));
        assert_eq!(store.value("synthetic").as_deref(), Some("new"));
        assert_eq!(generation(home.path(), "synthetic"), old_generation);
        assert!(fenced(keys.get("synthetic"), "synthetic"));
        store.clear_calls();
        assert!(matches!(
            keys.recover("synthetic", KeyRecovery::Recorded),
            Err(SecretError::RecoverySecretRequired(_))
        ));
        assert!(store.calls().is_empty());
        assert_eq!(
            keys.recover("synthetic", KeyRecovery::Reenter("new"))
                .unwrap(),
            KeyRecoveryOutcome::Recovered
        );
        assert_ne!(generation(home.path(), "synthetic"), old_generation);
        assert_eq!(keys.get("synthetic").unwrap(), "new");

        // The same boundary for a delete: recovery deletes again without a secret.
        fault_next_publication(step);
        assert!(matches!(
            keys.delete("synthetic"),
            Err(SecretError::MetadataCommitIncomplete)
        ));
        assert!(
            keys.list()
                .unwrap()
                .iter()
                .any(|row| row.provider == "synthetic")
        );
        assert!(fenced(keys.get("synthetic"), "synthetic"));
        store.clear_calls();
        assert_eq!(
            keys.recover("synthetic", KeyRecovery::Recorded).unwrap(),
            KeyRecoveryOutcome::Recovered
        );
        assert_eq!(store.calls(), ["delete"]);
        assert!(keys.list().unwrap().is_empty());
    }
}

#[test]
fn hs2_67sp63_post_rename_ack_loss_recovers_without_backend_writes() {
    let home = tempfile::tempdir().unwrap();
    let store = Synthetic::default();
    let keys = KeyRegistry::new(home.path(), store.clone());
    keys.set("synthetic", "old").unwrap();
    let old_generation = generation(home.path(), "synthetic");

    fault_next_publication(Step::Renamed);
    assert!(matches!(
        keys.set("synthetic", "new"),
        Err(SecretError::MetadataCommitIncomplete)
    ));
    let published = generation(home.path(), "synthetic");
    assert_ne!(published, old_generation, "the new map was already visible");
    assert!(fenced(keys.get("synthetic"), "synthetic"));
    // The cache observation also sees the fence and refuses eligibility.
    let observation = key_metadata_cache_observation(home.path(), "synthetic").unwrap();
    assert!(observation.recovery_required());
    assert!(!observation.is_cacheable());

    store.clear_calls();
    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Recorded).unwrap(),
        KeyRecoveryOutcome::AlreadyPublished
    );
    assert!(
        store.calls().is_empty(),
        "a finished operation is not redone"
    );
    assert_eq!(generation(home.path(), "synthetic"), published);
    let observation_after = key_metadata_cache_observation(home.path(), "synthetic").unwrap();
    assert!(observation_after.is_cacheable());
    assert!(!observation_after.same_document(&observation));
    assert_eq!(keys.get("synthetic").unwrap(), "new");
    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Recorded).unwrap(),
        KeyRecoveryOutcome::NothingPending
    );

    // A delete whose removal published but whose acknowledgement was lost.
    fault_next_publication(Step::Durable);
    assert!(matches!(
        keys.delete("synthetic"),
        Err(SecretError::MetadataCommitIncomplete)
    ));
    assert!(keys.list().unwrap().is_empty());
    store.clear_calls();
    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Recorded).unwrap(),
        KeyRecoveryOutcome::AlreadyPublished
    );
    assert!(store.calls().is_empty());
    assert!(matches!(
        keys.get("synthetic"),
        Err(SecretError::NotFound(_))
    ));
}

#[test]
fn hs2_67sp63_explicit_resolution_overrides_a_recorded_outcome() {
    let home = tempfile::tempdir().unwrap();
    let store = Synthetic::default();
    let keys = KeyRegistry::new(home.path(), store.clone());
    keys.set("synthetic", "old").unwrap();
    store.fail_next(Fault::AfterEffect);
    assert!(keys.set("synthetic", "new").is_err());
    store.clear_calls();
    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Delete).unwrap(),
        KeyRecoveryOutcome::Recovered
    );
    assert_eq!(store.calls(), ["delete"]);
    assert_eq!(store.value("synthetic"), None);
    assert!(keys.list().unwrap().is_empty());

    // Recovery that itself fails with an unknown outcome stays fenced and can be repeated.
    keys.set("synthetic", "old").unwrap();
    store.fail_next(Fault::AfterEffect);
    assert!(keys.set("synthetic", "new").is_err());
    store.fail_next(Fault::AfterEffect);
    assert!(matches!(
        keys.recover("synthetic", KeyRecovery::Reenter("again")),
        Err(SecretError::MetadataCommitIncomplete)
    ));
    assert!(fenced(keys.get("synthetic"), "synthetic"));
    assert_eq!(
        keys.recover("synthetic", KeyRecovery::Reenter("again"))
            .unwrap(),
        KeyRecoveryOutcome::Recovered
    );
    assert_eq!(keys.get("synthetic").unwrap(), "again");
}

#[test]
fn hs2_67sp63_unreadable_or_foreign_pending_record_still_fences() {
    for contents in [
        &b"{"[..],
        br#"{"version":9,"account":"synthetic","operation":"set","operation_id":"x"}"#,
        br#"{"version":1,"account":"other","operation":"delete","operation_id":"x","row_existed":true}"#,
    ] {
        let home = tempfile::tempdir().unwrap();
        let store = Synthetic::default();
        let keys = KeyRegistry::new(home.path(), store.clone());
        keys.set("synthetic", "old").unwrap();
        std::fs::write(pending_file(home.path(), "synthetic"), contents).unwrap();
        assert!(fenced(keys.get("synthetic"), "synthetic"));
        assert!(matches!(
            keys.set("synthetic", "new"),
            Err(SecretError::RecoveryRequired(_))
        ));
        // Without a trustworthy record nothing counts as already published.
        assert!(matches!(
            keys.recover("synthetic", KeyRecovery::Recorded),
            Err(SecretError::RecoverySecretRequired(_))
        ));
        assert_eq!(
            keys.recover("synthetic", KeyRecovery::Reenter("new"))
                .unwrap(),
            KeyRecoveryOutcome::Recovered
        );
        assert_eq!(keys.get("synthetic").unwrap(), "new");
    }
}

#[test]
fn hs2_67sp63_generation_less_rows_stay_compatible_and_public_metadata_is_unchanged() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join("keys.json"),
        r#"{"legacy":{"provider":"legacy","env":"HOTSHEET_API_KEY_LEGACY"}}"#,
    )
    .unwrap();
    let store = Synthetic::default();
    store
        .values
        .lock()
        .unwrap()
        .insert("legacy".into(), "v1".into());
    let keys = KeyRegistry::new(home.path(), store.clone());
    assert_eq!(keys.get("legacy").unwrap(), "v1");
    assert!(
        !key_metadata_cache_observation(home.path(), "legacy")
            .unwrap()
            .is_cacheable()
    );
    store.fail_next(Fault::AfterEffect);
    assert!(keys.set("legacy", "v2").is_err());
    // The fence applies to generation-less rows too, and keys.json stays legacy-shaped.
    assert!(fenced(keys.get("legacy"), "legacy"));
    assert_eq!(generation(home.path(), "legacy"), None);
    assert!(matches!(
        keys.recover("legacy", KeyRecovery::Recorded),
        Err(SecretError::RecoverySecretRequired(_))
    ));
    keys.recover("legacy", KeyRecovery::Reenter("v3")).unwrap();
    let text = std::fs::read_to_string(home.path().join("keys.json")).unwrap();
    assert!(!text.contains("pending") && !text.contains("operation"));
    let public = serde_json::to_value(keys.list().unwrap()).unwrap();
    assert_eq!(
        public,
        serde_json::json!([{"provider":"legacy","env":"HOTSHEET_API_KEY_LEGACY"}])
    );
    // The pending record never held the secret.
    assert!(!pending_file(home.path(), "legacy").exists());
}

#[test]
fn hs2_67sp63_pending_record_holds_no_secret_material() {
    let home = tempfile::tempdir().unwrap();
    let store = Synthetic::default();
    let keys = KeyRegistry::new(home.path(), store.clone());
    store.fail_next(Fault::AfterEffect);
    assert!(keys.set("synthetic", "synthetic-secret-value").is_err());
    let record = std::fs::read_to_string(pending_file(home.path(), "synthetic")).unwrap();
    assert!(!record.contains("synthetic-secret-value"));
    let parsed: serde_json::Value = serde_json::from_str(&record).unwrap();
    assert_eq!(parsed["operation"], "set");
    assert_eq!(parsed["account"], "synthetic");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(pending_file(home.path(), "synthetic"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "pending record must be owner-only");
    }
}

// A synthetic disk port only: no OsKeychain, native vault, account or network API.
struct DiskStore {
    root: PathBuf,
    exit_before_effect: bool,
    exit_after_effect: bool,
}
impl DiskStore {
    fn path(&self, account: &str) -> PathBuf {
        self.root.join(format!(
            "synthetic-{:x}",
            Sha256::digest(account.as_bytes())
        ))
    }
}
impl SecretStore for DiskStore {
    fn set(&self, account: &str, value: &str) -> Result<(), SecretError> {
        if self.exit_before_effect {
            std::process::exit(83);
        }
        std::fs::write(self.path(account), value)?;
        if self.exit_after_effect {
            std::process::exit(84);
        }
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        match std::fs::read_to_string(self.path(account)) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        match std::fs::remove_file(self.path(account)) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}
fn disk(root: &Path) -> DiskStore {
    DiskStore {
        root: root.into(),
        exit_before_effect: false,
        exit_after_effect: false,
    }
}

#[test]
#[ignore = "HS2-67SP63: launched only by the owned synthetic recovery parent"]
fn hs2_67sp63_owned_recovery_child() {
    let root = PathBuf::from(
        std::env::var_os("HS2_67SP63_CHILD_ROOT").expect("explicit private root required"),
    );
    let mode = std::env::var("HS2_67SP63_CHILD_MODE").unwrap();
    let keys = KeyRegistry::new(
        &root,
        DiskStore {
            root: root.clone(),
            exit_before_effect: mode == "pre-backend",
            exit_after_effect: mode == "post-backend",
        },
    );
    keys.set("synthetic", "interrupted").unwrap();
    panic!("owned recovery child did not reach its interruption boundary");
}

fn interrupted_child(root: &Path, mode: &str) -> Option<i32> {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--ignored",
            "--exact",
            "secrets::metadata_owner::recovery_tests::hs2_67sp63_owned_recovery_child",
        ])
        .env_clear();
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(root.join("owned-recovery-%p-%m.profraw")),
        )
        .env("HOME", root)
        .env("HOTSHEET_HOME", root)
        .env("TMPDIR", root)
        .env("HS2_67SP63_CHILD_ROOT", root)
        .env("HS2_67SP63_CHILD_MODE", mode)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command.status().unwrap().code()
}

#[test]
fn hs2_67sp63_process_interruption_before_or_after_backend_fences_a_fresh_process() {
    for (mode, code, backend_value) in [
        ("pre-backend", 83, Some("old")),
        ("post-backend", 84, Some("interrupted")),
    ] {
        let home = tempfile::tempdir().unwrap();
        let keys = KeyRegistry::new(home.path(), disk(home.path()));
        keys.set("synthetic", "old").unwrap();
        keys.set("unaffected", "kept").unwrap();
        let before = std::fs::read(home.path().join("keys.json")).unwrap();
        assert_eq!(interrupted_child(home.path(), mode), Some(code), "{mode}");

        // A fresh process sees the durable fence; the map was not published.
        let fresh = KeyRegistry::new(home.path(), disk(home.path()));
        assert_eq!(
            std::fs::read(home.path().join("keys.json")).unwrap(),
            before
        );
        assert_eq!(
            disk(home.path()).get("synthetic").unwrap().as_deref(),
            backend_value
        );
        assert!(fenced(fresh.get("synthetic"), "synthetic"));
        assert!(matches!(
            fresh.set("synthetic", "later"),
            Err(SecretError::RecoveryRequired(_))
        ));
        assert_eq!(fresh.get("unaffected").unwrap(), "kept");
        fresh.set("unaffected", "progressed").unwrap();
        assert!(matches!(
            fresh.recover("synthetic", KeyRecovery::Recorded),
            Err(SecretError::RecoverySecretRequired(_))
        ));
        assert_eq!(
            fresh
                .recover("synthetic", KeyRecovery::Reenter("reentered"))
                .unwrap(),
            KeyRecoveryOutcome::Recovered
        );
        assert_eq!(fresh.get("synthetic").unwrap(), "reentered");
        assert_eq!(
            fresh.recover("synthetic", KeyRecovery::Recorded).unwrap(),
            KeyRecoveryOutcome::NothingPending
        );
        assert_eq!(fresh.get("unaffected").unwrap(), "progressed");
    }
}
