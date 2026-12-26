//! Credential reads for the local-only live test tiers (HS2-JMPW92), through the
//! credential resolver (HS2-77WFZ4).
//!
//! `op run --env-file=.env` injects each tier's token as an environment variable, read as a
//! `vault_read` reference over [`EnvironmentVault`]. The GitHub tiers also accept the
//! `github-live` key in the machine registry, read as a `static` reference. The live tier is
//! a consumer, not a provider connection, so it declares its own strategies
//! ([`LIVE_TIER_STRATEGIES`]).

use hotsheet_ticketing::credential_resolution::{
    Capabilities, CredentialError, CredentialRef, EnvironmentVault, KeyReadError, RegistryRead,
    Resolver, Source, Strategy, SystemClock, resolve_registry_key,
};
use hotsheet_ticketing::{KeyRegistry, OsKeychain, SecretStore};

/// The strategies a live tier accepts.
pub const LIVE_TIER_STRATEGIES: [Strategy; 2] = [Strategy::Static, Strategy::VaultRead];

const CONSUMER: &str = "live-tier";

/// The token in environment variable `variable`, or `Ok(None)` when it is not set.
pub fn environment_token(variable: &str) -> Result<Option<String>, CredentialError> {
    vault_token(&EnvironmentVault, variable)
}

fn vault_token(
    vault: &(impl hotsheet_ticketing::credential_resolution::Vault + Clone + 'static),
    variable: &str,
) -> Result<Option<String>, CredentialError> {
    // The vault source never reads the secret store; this view only satisfies the type.
    let mut resolver = Resolver::new(NoSecrets, Box::new(SystemClock));
    let reference = CredentialRef(variable.to_owned());
    resolver.register(
        reference.clone(),
        Source::VaultRead {
            vault: Box::new(vault.clone()),
            item: variable.to_owned(),
        },
        Capabilities::of(&LIVE_TIER_STRATEGIES),
    );
    match resolver.resolve(&reference, CONSUMER) {
        Ok(resolved) => Ok(Some(resolved.value)),
        Err(CredentialError::Missing(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// A live tier's required token; panics with the variable's name when it is unset.
pub fn live_token(variable: &str) -> String {
    match environment_token(variable) {
        Ok(Some(token)) => token,
        Ok(None) => panic!("{variable} must be set for this live test"),
        Err(error) => panic!("{variable} could not be read: {error}"),
    }
}

/// The GitHub live tiers' token: `HOTSHEET_GITHUB_LIVE_TOKEN`, else the `github-live` key.
pub fn github_live_token() -> String {
    github_token_from(
        environment_token("HOTSHEET_GITHUB_LIVE_TOKEN"),
        &KeyRegistry::new("", OsKeychain),
    )
}

fn github_token_from<S: SecretStore>(
    environment: Result<Option<String>, CredentialError>,
    keys: &KeyRegistry<S>,
) -> String {
    if let Ok(Some(token)) = environment {
        return token;
    }
    let stored: Result<String, KeyReadError> = resolve_registry_key(
        keys,
        RegistryRead::WithEnvironment,
        "github",
        "github-live",
        CONSUMER,
    );
    stored.expect("HOTSHEET_GITHUB_LIVE_TOKEN or OS-keychain entry 'github-live'")
}

struct NoSecrets;

impl SecretStore for NoSecrets {
    fn set(&self, _: &str, _: &str) -> Result<(), hotsheet_ticketing::SecretError> {
        Err(unavailable())
    }
    fn get(&self, _: &str) -> Result<Option<String>, hotsheet_ticketing::SecretError> {
        Err(unavailable())
    }
    fn delete(&self, _: &str) -> Result<bool, hotsheet_ticketing::SecretError> {
        Err(unavailable())
    }
}

fn unavailable() -> hotsheet_ticketing::SecretError {
    hotsheet_ticketing::SecretError::Unavailable("a live tier reads no secret store".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_sync::LockExt;
    use hotsheet_ticketing::credential_resolution::fixtures::{FakeVault, MemorySecrets};

    #[test]
    fn hs2_77wfz4_live_tier_tokens_resolve_as_vault_reads() {
        let vault = FakeVault::default();
        assert_eq!(
            vault_token(&vault, "HOTSHEET_SYNTHETIC_LIVE_TOKEN"),
            Ok(None)
        );
        vault.0.lock_or_recover().insert(
            "HOTSHEET_SYNTHETIC_LIVE_TOKEN".into(),
            ("synthetic-live".into(), 60),
        );
        assert_eq!(
            vault_token(&vault, "HOTSHEET_SYNTHETIC_LIVE_TOKEN"),
            Ok(Some("synthetic-live".into()))
        );
    }

    #[test]
    fn hs2_77wfz4_the_environment_vault_reads_a_set_variable_only() {
        // SAFETY: nextest runs each test in its own process; no other thread reads it.
        unsafe { std::env::set_var("HOTSHEET_SYNTHETIC_LIVE_77WF", "from-env") };
        assert_eq!(
            environment_token("HOTSHEET_SYNTHETIC_LIVE_77WF"),
            Ok(Some("from-env".into()))
        );
        assert_eq!(live_token("HOTSHEET_SYNTHETIC_LIVE_77WF"), "from-env");
        // SAFETY: as above.
        unsafe { std::env::remove_var("HOTSHEET_SYNTHETIC_LIVE_77WF") };
        assert_eq!(environment_token("HOTSHEET_SYNTHETIC_LIVE_77WF"), Ok(None));
        let unset =
            std::panic::catch_unwind(|| live_token("HOTSHEET_SYNTHETIC_LIVE_77WF")).unwrap_err();
        assert!(
            unset
                .downcast_ref::<String>()
                .is_some_and(|message| message.contains("HOTSHEET_SYNTHETIC_LIVE_77WF")),
        );
    }

    #[test]
    fn hs2_77wfz4_github_live_token_prefers_the_variable_then_the_static_key() {
        let home = tempfile::tempdir().unwrap();
        let keys = KeyRegistry::new(home.path(), MemorySecrets::default());
        keys.set("github-live", "synthetic-stored").unwrap();
        assert_eq!(
            github_token_from(Ok(Some("synthetic-env".into())), &keys),
            "synthetic-env"
        );
        assert_eq!(github_token_from(Ok(None), &keys), "synthetic-stored");
        keys.delete("github-live").unwrap();
        let missing = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            github_token_from(Ok(None), &keys)
        }));
        assert!(missing.is_err());
    }
}
