//! HS2-77WFZ4: pasted registry keys resolve as static references with unchanged behavior.

use hotsheet_sync::LockExt;

use super::fixtures::MemorySecrets;
use super::*;

fn registry() -> (tempfile::TempDir, KeyRegistry<MemorySecrets>) {
    let home = tempfile::tempdir().unwrap();
    let keys = KeyRegistry::new(home.path(), MemorySecrets::default());
    (home, keys)
}

#[test]
fn hs2_77wfz4_each_provider_kind_declares_its_strategies() {
    // HS2-HP35HT: Jira adds its Atlassian OAuth 2.0 (3LO) sign-in.
    for kind in ["github", "jira"] {
        assert_eq!(
            provider_capabilities(kind),
            Capabilities::of(&[Strategy::Static, Strategy::OAuthRefresh]),
            "{kind}"
        );
    }
    for kind in ["gitlab", "plugin.synthetic"] {
        assert_eq!(
            provider_capabilities(kind),
            Capabilities::of(&[Strategy::Static]),
            "{kind}"
        );
    }
}

/// stored → replaced (seen on the next read, no cross-read cache) → deleted (NotFound,
/// worded exactly as a direct registry read) → stored again.
#[test]
fn hs2_77wfz4_registry_keys_resolve_as_static_references_without_cross_read_caching() {
    let (_home, keys) = registry();
    let read = |keys: &KeyRegistry<MemorySecrets>| {
        resolve_registry_key(
            keys,
            RegistryRead::WithEnvironment,
            "jira",
            "synthetic-jira",
            "jira",
        )
    };
    keys.set("synthetic-jira", "key-1").unwrap();
    assert_eq!(read(&keys).unwrap(), "key-1");
    keys.set("synthetic-jira", "key-2").unwrap();
    assert_eq!(read(&keys).unwrap(), "key-2");
    keys.delete("synthetic-jira").unwrap();
    let direct = keys.get("synthetic-jira").unwrap_err().to_string();
    match read(&keys) {
        Err(KeyReadError::Secret(SecretError::NotFound(name))) => {
            assert_eq!(name, "synthetic-jira");
            assert_eq!(SecretError::NotFound(name).to_string(), direct);
        }
        other => panic!("expected NotFound, got {other:?}"),
    }
    keys.set("synthetic-jira", "key-3").unwrap();
    assert_eq!(read(&keys).unwrap(), "key-3");
}

#[test]
fn hs2_77wfz4_environment_override_applies_only_to_the_environment_read() {
    let (_home, keys) = registry();
    keys.set("synthetic-env-77wf", "stored").unwrap();
    // SAFETY: nextest runs each test in its own process; no other thread reads this variable.
    unsafe { std::env::set_var("HOTSHEET_API_KEY_SYNTHETIC_ENV_77WF", "from-env") };
    let with_env = resolve_registry_key(
        &keys,
        RegistryRead::WithEnvironment,
        "gitlab",
        "synthetic-env-77wf",
        "gitlab",
    )
    .unwrap();
    let exact = resolve_registry_key(
        &keys,
        RegistryRead::Exact,
        "plugin.synthetic",
        "synthetic-env-77wf",
        "installed-source",
    )
    .unwrap();
    // SAFETY: as above.
    unsafe { std::env::remove_var("HOTSHEET_API_KEY_SYNTHETIC_ENV_77WF") };
    assert_eq!((with_env.as_str(), exact.as_str()), ("from-env", "stored"));
}

#[test]
fn hs2_77wfz4_storage_failures_keep_their_original_type_and_wording() {
    struct Offline;
    impl SecretStore for Offline {
        fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
            Err(SecretError::Unavailable("synthetic offline".into()))
        }
        fn get(&self, _: &str) -> Result<Option<String>, SecretError> {
            Err(SecretError::Unavailable("synthetic offline".into()))
        }
        fn delete(&self, _: &str) -> Result<bool, SecretError> {
            Err(SecretError::Unavailable("synthetic offline".into()))
        }
    }
    let home = tempfile::tempdir().unwrap();
    let keys = KeyRegistry::new(home.path(), Offline);
    let direct = keys.get("synthetic-gitlab").unwrap_err().to_string();
    match resolve_registry_key(
        &keys,
        RegistryRead::WithEnvironment,
        "gitlab",
        "synthetic-gitlab",
        "gitlab",
    ) {
        Err(KeyReadError::Secret(error @ SecretError::Unavailable(_))) => {
            assert_eq!(error.to_string(), direct);
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    // An invalid name is refused as before, not reported as missing.
    let (_home, keys) = registry();
    assert!(matches!(
        resolve_registry_key(&keys, RegistryRead::Exact, "jira", "bad name", "jira"),
        Err(KeyReadError::Secret(SecretError::InvalidProvider(_)))
    ));
}

#[test]
fn hs2_77wfz4_a_provider_without_the_static_strategy_never_reads_the_store() {
    #[derive(Clone, Default)]
    struct Counting(std::sync::Arc<std::sync::atomic::AtomicUsize>);
    impl SecretStore for Counting {
        fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
            Ok(())
        }
        fn get(&self, _: &str) -> Result<Option<String>, SecretError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Some("synthetic".into()))
        }
        fn delete(&self, _: &str) -> Result<bool, SecretError> {
            Ok(true)
        }
    }
    let home = tempfile::tempdir().unwrap();
    let counting = Counting::default();
    let keys = KeyRegistry::new(home.path(), counting.clone());
    assert!(matches!(
        resolve_key_with(
            &keys,
            RegistryRead::Exact,
            Capabilities::of(&[Strategy::OAuthRefresh]),
            "synthetic-oauth-only",
            "c"
        ),
        Err(KeyReadError::Credential(CredentialError::Unsupported {
            strategy: "static"
        }))
    ));
    assert_eq!(counting.0.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn hs2_77wfz4_a_static_read_is_audited_without_its_value() {
    #[derive(Clone, Default)]
    struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock_or_recover().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (_home, keys) = registry();
    keys.set("synthetic-audited", "pasted-secret-value")
        .unwrap();
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        resolve_registry_key(
            &keys,
            RegistryRead::WithEnvironment,
            "jira",
            "synthetic-audited",
            "jira",
        )
        .unwrap();
        let _ = resolve_registry_key(
            &keys,
            RegistryRead::WithEnvironment,
            "jira",
            "synthetic-absent",
            "jira",
        );
    });
    let log = String::from_utf8(capture.0.lock_or_recover().clone()).unwrap();
    assert!(
        log.contains("credential resolved")
            && log.contains("synthetic-audited")
            && log.contains("strategy=\"static\"")
            && log.contains("consumer=\"jira\""),
        "{log}"
    );
    assert!(
        log.contains("credential not resolved") && log.contains("synthetic-absent"),
        "{log}"
    );
    assert!(!log.contains("pasted-secret-value"), "{log}");
}
