//! Shared persistence and refresh for GitHub App device credentials. Both the HTTP server and
//! headless CLI keep the bundle in the OS keychain and pass only its access token to providers.
//! Every token read resolves through the credential contract (HS2-BTPA9Q): a device sign-in
//! bundle is an `oauth_refresh` grant, a personal token a `static` reference.

use std::cell::RefCell;

use hotsheet_ticketing::connection_removal::MANAGED_CREDENTIAL_PREFIX;
use hotsheet_ticketing::credential_resolution::{
    CredentialError, CredentialRef, EndpointError as TokenEndpointError, FixedClock, Grant,
    GrantStore, KeyReadError, MintedToken, RegistryRead, Resolver, Source, TokenEndpoint,
    provider_capabilities, resolve_grant, resolve_registry_key,
};
use hotsheet_ticketing::{
    KeyMetadata, KeyRegistry, ProviderConnection, ProviderError, SecretError, SecretStore,
};
use hotsheet_ticketing::{
    ProviderConfigRegistry,
    github_endpoint::{
        BundleOrigin, Decision, EndpointError, EndpointRegistry, Observation, ReadProof, State,
        validate_bundle_origin,
    },
};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use serde_json::{Value, json};

use crate::{GitHubDeviceClient, GitHubDeviceError, GitHubTokenBundle, credential_reference};

#[cfg(test)]
mod read_tests;

#[derive(Debug, thiserror::Error)]
pub enum GitHubCredentialError {
    #[error("GitHub source requires endpoint review or a fresh read")]
    Endpoint(#[from] EndpointError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("stored GitHub authorization is invalid: {0}")]
    Invalid(String),
    #[error("GitHub authorization expired; sign in with GitHub again")]
    Expired,
    #[error("GitHub authorization could not be refreshed; sign in again: {0}")]
    Refresh(#[from] GitHubDeviceError),
    #[error(transparent)]
    Credential(#[from] CredentialError),
}

impl From<KeyReadError> for GitHubCredentialError {
    fn from(error: KeyReadError) -> Self {
        match error {
            KeyReadError::Secret(error) => Self::Secret(error),
            KeyReadError::Credential(error) => Self::Credential(error),
        }
    }
}

pub fn store_device_authorization<S: SecretStore>(
    keys: &KeyRegistry<S>,
    reference: &str,
    client_id: &str,
    web_base: &str,
    token: &GitHubTokenBundle,
    now: i64,
) -> Result<(), SecretError> {
    let stored = json!({"kind":"github_app","client_id":client_id,"web_base":web_base,"obtained_at":now,"token":token});
    keys.set(reference, &stored.to_string())?;
    // The web origin is not secret: keep it beside the name so an account no source uses yet
    // still reports its host (HS2-16MYXN).
    keys.record_site(reference, web_base)
}

/// The registry's credentials, after recording the web origin of every Hot Sheet GitHub
/// sign-in stored before `keys.json` kept one (HS2-16MYXN). Each such bundle is read from
/// the keychain once; its `web_base` is then kept as non-secret metadata, so later listings
/// need no keychain read. A bundle that cannot be read stays without a site rather than
/// failing the listing. Shared by `GET /accounts` and `hotsheet account list`.
pub fn credentials_with_sites<S: SecretStore>(
    keys: &KeyRegistry<S>,
) -> Result<Vec<KeyMetadata>, SecretError> {
    let mut listed = keys.list()?;
    for key in &mut listed {
        if key.site.is_some() || !key.provider.starts_with(MANAGED_CREDENTIAL_PREFIX) {
            continue;
        }
        let Some(site) = keys
            .get(&key.provider)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .filter(|stored| stored.get("kind").and_then(Value::as_str) == Some("github_app"))
            .and_then(|stored| {
                stored
                    .get("web_base")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
        else {
            continue;
        };
        if keys.record_site(&key.provider, &site).is_ok() {
            key.site = Some(site.trim_end_matches('/').to_owned());
        }
    }
    Ok(listed)
}

/// HS2-6H8ZY6: one immutable selected-source proof survives every effect and return.
pub struct ConnectionRead<'a, S: SecretStore> {
    registry: &'a ProviderConfigRegistry,
    keys: &'a KeyRegistry<S>,
    connection: ProviderConnection,
    proof: Option<ReadProof>,
}

impl<'a, S: SecretStore> ConnectionRead<'a, S> {
    pub fn capture(
        registry: &'a ProviderConfigRegistry,
        connection: &ProviderConnection,
        keys: &'a KeyRegistry<S>,
    ) -> Result<Self, GitHubCredentialError> {
        let proof = if connection.is_provider(ProviderKind::GitHub) {
            Some(EndpointRegistry::new(registry).capture_read(connection)?)
        } else {
            None
        };
        Ok(Self {
            registry,
            keys,
            connection: connection.clone(),
            proof,
        })
    }

    pub fn connection(&self) -> &ProviderConnection {
        &self.connection
    }

    pub fn check(&self) -> Result<(), GitHubCredentialError> {
        let Some(proof) = &self.proof else {
            return Ok(());
        };
        let owner = EndpointRegistry::new(self.registry);
        owner.check_current(proof)?;
        let observation = match State::load(&self.connection)?.map(|state| state.decision) {
            Some(Decision::Inferred { credential_ref, .. }) => self
                .keys
                .list()
                .ok()
                .and_then(|entries| {
                    entries
                        .into_iter()
                        .find(|entry| entry.provider == credential_ref)
                        .and_then(|entry| entry.site)
                })
                .map_or(Observation::Unavailable, |site| Observation::Available {
                    credential_ref,
                    site,
                }),
            _ => Observation::Unavailable,
        };
        owner.check_read(proof, &observation)?;
        Ok(())
    }
}

pub fn connection_access_token<S: SecretStore>(
    read: &ConnectionRead<'_, S>,
    now: i64,
) -> Result<String, GitHubCredentialError> {
    connection_token_with(read, now, None, |client_id, web_base, refresh| {
        Ok(GitHubDeviceClient::live(client_id, web_base).refresh(refresh)?)
    })
}

/// Read a reviewed source for a client pinned to the public GitHub.com API.
/// A stored enterprise device grant must never refresh or reach that API.
pub fn public_connection_access_token<S: SecretStore>(
    read: &ConnectionRead<'_, S>,
    now: i64,
) -> Result<String, GitHubCredentialError> {
    connection_token_with(
        read,
        now,
        Some("https://github.com"),
        |client_id, web_base, refresh| {
            Ok(GitHubDeviceClient::live(client_id, web_base).refresh(refresh)?)
        },
    )
}

fn connection_token_with<S: SecretStore>(
    read: &ConnectionRead<'_, S>,
    now: i64,
    required_web_origin: Option<&str>,
    refresh: impl FnOnce(&str, &str, &str) -> Result<GitHubTokenBundle, GitHubCredentialError>,
) -> Result<String, GitHubCredentialError> {
    read.check()?;
    let connection = read.connection();
    let reference = credential_reference(connection)?;
    if let Some(expected) = required_web_origin {
        if !connection.is_provider(ProviderKind::GitHub) {
            return Err(EndpointError::Conflict.into());
        }
        require_labeled_origin(read.keys, reference, expected)?;
    }
    if connection.is_provider(ProviderKind::Jira)
        && let Some(cloud_id) = connection
            .settings
            .get(crate::jira::CLOUD_ID_SETTING)
            .and_then(Value::as_str)
    {
        // HS2-HP35HT: an Atlassian OAuth sign-in resolves as an `oauth_refresh` grant.
        return Ok(crate::jira_oauth::access_token(
            read.keys, reference, cloud_id, now,
        )?);
    }
    if connection.is_provider(ProviderKind::GitLab)
        && crate::gitlab_oauth::uses_oauth(&connection.settings)
    {
        // HS2-TQJBTF: a GitLab OAuth sign-in resolves as an `oauth_refresh` grant for the
        // source's own instance.
        let api_base = connection
            .settings
            .get("api_base")
            .and_then(Value::as_str)
            .map_or_else(
                || crate::gitlab_oauth::api_base_for(crate::gitlab_oauth::GITLAB_COM),
                str::to_owned,
            );
        return Ok(crate::gitlab_oauth::access_token(
            read.keys, reference, &api_base, now,
        )?);
    }
    if !connection.is_provider(ProviderKind::GitHub) {
        // HS2-77WFZ4: a pasted key (Jira, GitLab) resolves as a static reference.
        let key = resolve_registry_key(
            read.keys,
            RegistryRead::WithEnvironment,
            &connection.provider,
            reference,
            &connection.provider,
        )?;
        return Ok(key);
    }
    let raw = read.keys.get(reference)?;
    let origin = match serde_json::from_str::<Value>(&raw)
        .ok()
        .filter(|stored| stored.get("kind").and_then(Value::as_str) == Some("github_app"))
    {
        None => BundleOrigin::Missing,
        Some(stored) => stored
            .get("web_base")
            .and_then(Value::as_str)
            .map_or(BundleOrigin::Invalid, |site| {
                BundleOrigin::Known(site.into())
            }),
    };
    if let Some(expected) = required_web_origin {
        require_labeled_origin(read.keys, reference, expected)?;
        match &origin {
            BundleOrigin::Missing => {}
            BundleOrigin::Invalid => return Err(EndpointError::Unavailable.into()),
            BundleOrigin::Known(site) => require_web_origin(expected, site)?,
        }
    }
    validate_bundle_origin(connection, &origin)?;
    read.check()?;
    // HS2-BTPA9Q: the bundle resolves through the credential contract; the reviewed read is
    // re-checked before each refresh, re-read and save.
    let token = resolve_token(
        &raw,
        now,
        &BundleAccess {
            reference,
            check: &|| read.check(),
            reread: &|| Ok(read.keys.get(reference)?),
            write: &|updated| Ok(read.keys.set(reference, updated)?),
        },
        refresh,
    )?;
    read.check()?;
    Ok(token)
}

fn require_labeled_origin<S: SecretStore>(
    keys: &KeyRegistry<S>,
    reference: &str,
    expected: &str,
) -> Result<(), GitHubCredentialError> {
    if let Some(site) = keys
        .list()?
        .into_iter()
        .find(|key| key.provider == reference)
        .and_then(|key| key.site)
    {
        require_web_origin(expected, &site)?;
    }
    Ok(())
}

fn require_web_origin(expected: &str, site: &str) -> Result<(), EndpointError> {
    let site = hotsheet_ticketing::github_origin::normalize_web_base(site)
        .map_err(|_| EndpointError::Unavailable)?;
    if site != expected {
        return Err(EndpointError::Drift);
    }
    Ok(())
}

/// Resolve a bundle already read from the keychain, for an explicit account lookup that
/// must not read the same keychain item twice (HS2-6H8ZY6): even a due device grant is
/// re-read from the value already in hand under its refresh lock (HS2-BTPA9Q), so only
/// connection reads pick up a refresh another thread saved meanwhile.
pub fn access_token_from_raw<S: SecretStore>(
    raw: &str,
    keys: &KeyRegistry<S>,
    reference: &str,
    now: i64,
) -> Result<String, GitHubCredentialError> {
    resolve_token(
        raw,
        now,
        &BundleAccess {
            reference,
            check: &|| Ok(()),
            reread: &|| Ok(raw.to_owned()),
            write: &|updated| Ok(keys.set(reference, updated)?),
        },
        |client_id, web_base, refresh| {
            Ok(GitHubDeviceClient::live(client_id, web_base).refresh(refresh)?)
        },
    )
}

/// How one token read reaches its keychain item (HS2-BTPA9Q). `check` re-checks the
/// reviewed connection read (a no-op for an explicit account lookup) before every refresh,
/// re-read and save.
struct BundleAccess<'a> {
    reference: &'a str,
    check: &'a dyn Fn() -> Result<(), GitHubCredentialError>,
    reread: &'a dyn Fn() -> Result<String, GitHubCredentialError>,
    write: &'a dyn Fn(&str) -> Result<(), GitHubCredentialError>,
}

/// The audit consumer of every GitHub token read.
const CONSUMER: &str = "github";
/// A device sign-in's access token is refreshed this many seconds before it expires.
const BUNDLE_REFRESH_MARGIN: i64 = 60;

/// Resolve a GitHub credential value through the credential contract (HS2-BTPA9Q). A device
/// sign-in bundle is an `oauth_refresh` grant ([`BundleGrant`]); anything else is a personal
/// token, resolved as a `static` reference over the value already read.
fn resolve_token(
    raw: &str,
    now: i64,
    access: &BundleAccess<'_>,
    refresh: impl FnOnce(&str, &str, &str) -> Result<GitHubTokenBundle, GitHubCredentialError>,
) -> Result<String, GitHubCredentialError> {
    let reference = CredentialRef(access.reference.to_owned());
    let capabilities = provider_capabilities("github");
    let Some(stored) = device_bundle(raw) else {
        let mut resolver = Resolver::new(AlreadyRead(raw), Box::new(FixedClock(now)));
        resolver.register(
            reference.clone(),
            Source::Static {
                account: access.reference.to_owned(),
            },
            capabilities,
        );
        return Ok(resolver.resolve(&reference, CONSUMER)?.value);
    };
    let failure = RefCell::new(None);
    let stored = RefCell::new(stored);
    let grant = BundleGrant {
        stored: &stored,
        access,
        now,
        failure: &failure,
    };
    let endpoint = BundleEndpoint {
        stored: &stored,
        refresh: RefCell::new(Some(refresh)),
        failure: &failure,
    };
    let resolved = resolve_grant(&reference, &grant, &endpoint, &capabilities, now, CONSUMER);
    match resolved {
        Ok(resolved) => Ok(resolved.value),
        Err(error) => Err(failure.take().unwrap_or(match error {
            CredentialError::Expired(_) => GitHubCredentialError::Expired,
            other => other.into(),
        })),
    }
}

/// The stored value as a device sign-in bundle, or `None` for a personal token.
fn device_bundle(raw: &str) -> Option<Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .filter(|stored| stored.get("kind").and_then(Value::as_str) == Some("github_app"))
}

/// The non-secret bundle fields a grant carries as details.
fn bundle_details(token: &GitHubTokenBundle) -> serde_json::Map<String, Value> {
    let mut details = serde_json::Map::new();
    if let Some(seconds) = token.refresh_token_expires_in {
        details.insert("refresh_token_expires_in".into(), seconds.into());
    }
    if let Some(kind) = &token.token_type {
        details.insert("token_type".into(), kind.clone().into());
    }
    if let Some(scope) = &token.scope {
        details.insert("scope".into(), scope.clone().into());
    }
    details
}

fn text<'v>(stored: &'v Value, field: &str, fallback: &'v str) -> &'v str {
    stored
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
}

/// A [`SecretStore`] view of a personal token already read from the keychain.
struct AlreadyRead<'a>(&'a str);

impl SecretStore for AlreadyRead<'_> {
    fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("a token read never writes".into()))
    }
    fn get(&self, _: &str) -> Result<Option<String>, SecretError> {
        Ok(Some(self.0.to_owned()))
    }
    fn delete(&self, _: &str) -> Result<bool, SecretError> {
        Err(SecretError::Unavailable(
            "a token read never deletes".into(),
        ))
    }
}

/// GitHub's device sign-in bundle as a persisted grant (HS2-BTPA9Q): the access token,
/// `obtained_at + expires_in` and the refresh token live in one keychain item. Loading uses
/// the bundle already read; a refresh re-reads it under the refresh lock and refuses a
/// different sign-in; saving rewrites the whole bundle with `obtained_at = now`. The typed
/// [`GitHubCredentialError`] of any step is kept in `failure` and returned unchanged.
struct BundleGrant<'a, 'r> {
    stored: &'a RefCell<Value>,
    access: &'a BundleAccess<'r>,
    now: i64,
    failure: &'a RefCell<Option<GitHubCredentialError>>,
}

impl BundleGrant<'_, '_> {
    fn fail(&self, error: GitHubCredentialError) -> CredentialError {
        let shown = CredentialError::Source(error.to_string());
        *self.failure.borrow_mut() = Some(error);
        shown
    }
}

impl GrantStore for BundleGrant<'_, '_> {
    fn load(&self) -> Result<Option<Grant>, CredentialError> {
        let stored = self.stored.borrow();
        let token: GitHubTokenBundle =
            serde_json::from_value(stored.get("token").cloned().unwrap_or_default())
                .map_err(|error| self.fail(GitHubCredentialError::Invalid(error.to_string())))?;
        let obtained = stored
            .get("obtained_at")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let details = bundle_details(&token);
        Ok(Some(Grant {
            expires_at: token
                .expires_in
                .map(|seconds| obtained.saturating_add(i64::try_from(seconds).unwrap_or(i64::MAX))),
            refresh_token: token.refresh_token,
            access_token: Some(token.access_token),
            details,
        }))
    }

    fn reload(&self) -> Result<Option<Grant>, CredentialError> {
        (self.access.check)().map_err(|error| self.fail(error))?;
        let raw = (self.access.reread)().map_err(|error| self.fail(error))?;
        let current = device_bundle(&raw).filter(|current| {
            let before = self.stored.borrow();
            ["client_id", "web_base"]
                .iter()
                .all(|field| current.get(field) == before.get(field))
        });
        let Some(current) = current else {
            return Err(self.fail(EndpointError::Drift.into()));
        };
        *self.stored.borrow_mut() = current;
        self.load()
    }

    fn save(&self, grant: &Grant) -> Result<(), CredentialError> {
        (self.access.check)().map_err(|error| self.fail(error))?;
        let detail = |field: &str| grant.details.get(field);
        let token = GitHubTokenBundle {
            access_token: grant.access_token.clone().unwrap_or_default(),
            refresh_token: grant.refresh_token.clone(),
            expires_in: grant
                .expires_at
                .map(|at| u64::try_from(at.saturating_sub(self.now)).unwrap_or(0)),
            refresh_token_expires_in: detail("refresh_token_expires_in").and_then(Value::as_u64),
            token_type: detail("token_type")
                .and_then(Value::as_str)
                .map(str::to_owned),
            scope: detail("scope").and_then(Value::as_str).map(str::to_owned),
        };
        let mut stored = self.stored.borrow().clone();
        stored["obtained_at"] = self.now.into();
        stored["token"] = serde_json::to_value(&token)
            .map_err(|error| self.fail(GitHubCredentialError::Invalid(error.to_string())))?;
        (self.access.write)(&stored.to_string()).map_err(|error| self.fail(error))?;
        *self.stored.borrow_mut() = stored;
        Ok(())
    }

    fn before_refresh(&self) -> Result<(), CredentialError> {
        (self.access.check)().map_err(|error| self.fail(error))
    }

    fn refresh_margin(&self) -> i64 {
        BUNDLE_REFRESH_MARGIN
    }

    fn lock_key(&self) -> String {
        format!("github-bundle:{}", self.access.reference)
    }
}

/// GitHub's device token endpoint for one bundle: the client id and web base come from the
/// bundle being refreshed.
struct BundleEndpoint<'a, F> {
    stored: &'a RefCell<Value>,
    refresh: RefCell<Option<F>>,
    failure: &'a RefCell<Option<GitHubCredentialError>>,
}

impl<F> TokenEndpoint for BundleEndpoint<'_, F>
where
    F: FnOnce(&str, &str, &str) -> Result<GitHubTokenBundle, GitHubCredentialError>,
{
    fn refresh(&self, refresh_token: &str) -> Result<MintedToken, TokenEndpointError> {
        let Some(refresh) = self.refresh.borrow_mut().take() else {
            return Err(TokenEndpointError::Failed(
                "a GitHub bundle refreshes once per read".into(),
            ));
        };
        let (client_id, web_base) = {
            let stored = self.stored.borrow();
            (
                text(&stored, "client_id", "").to_owned(),
                text(&stored, "web_base", "https://github.com").to_owned(),
            )
        };
        match refresh(&client_id, &web_base, refresh_token) {
            Ok(token) => {
                let details = bundle_details(&token);
                Ok(MintedToken {
                    access_token: token.access_token,
                    expires_in: token
                        .expires_in
                        .map(|seconds| i64::try_from(seconds).unwrap_or(i64::MAX)),
                    refresh_token: token.refresh_token,
                    details,
                })
            }
            Err(error) => {
                let shown = TokenEndpointError::Failed(error.to_string());
                *self.failure.borrow_mut() = Some(error);
                Err(shown)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_sync::LockExt;
    use hotsheet_sync::secret::SecretString;
    use std::sync::{Arc, Mutex};

    #[test]
    fn hs2_hwc0fs_partial_metadata_error_keeps_typed_credential_conversion() {
        let error = GitHubCredentialError::from(SecretError::MetadataCommitIncomplete);
        assert!(matches!(
            error,
            GitHubCredentialError::Secret(SecretError::MetadataCommitIncomplete)
        ));
        assert_eq!(
            error.to_string(),
            SecretError::MetadataCommitIncomplete.to_string()
        );
    }

    #[derive(Clone, Default)]
    struct MemorySecrets(Arc<Mutex<std::collections::HashMap<String, String>>>);

    impl SecretStore for MemorySecrets {
        fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
            self.0
                .lock_or_recover()
                .insert(account.into(), secret.into());
            Ok(())
        }
        fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
            Ok(self.0.lock_or_recover().get(account).cloned())
        }
        fn delete(&self, account: &str) -> Result<bool, SecretError> {
            Ok(self.0.lock_or_recover().remove(account).is_some())
        }
    }

    /// Resolve `raw` with no reviewed read to re-check; a re-read returns `raw` unchanged.
    fn resolve(
        raw: &str,
        now: i64,
        refresh: impl FnOnce(&str, &str, &str) -> Result<GitHubTokenBundle, GitHubCredentialError>,
        save: impl Fn(&str) -> Result<(), GitHubCredentialError>,
    ) -> Result<String, GitHubCredentialError> {
        let reread = raw.to_owned();
        resolve_token(
            raw,
            now,
            &BundleAccess {
                reference: "synthetic-bundle",
                check: &|| Ok(()),
                reread: &|| Ok(reread.clone()),
                write: &save,
            },
            refresh,
        )
    }

    fn bundle(access: &str, refresh: Option<&str>) -> GitHubTokenBundle {
        GitHubTokenBundle {
            access_token: access.into(),
            refresh_token: refresh.map(SecretString::from),
            expires_in: Some(120),
            refresh_token_expires_in: None,
            token_type: None,
            scope: None,
        }
    }

    #[test]
    fn raw_and_live_bundles_follow_the_same_refresh_boundary() {
        assert_eq!(
            resolve(
                "personal-token",
                100,
                |_, _, _| unreachable!(),
                |_| unreachable!()
            )
            .unwrap(),
            "personal-token"
        );
        let raw = json!({"kind":"github_app","client_id":"IvTest12345678","web_base":"https://github.test","obtained_at":100,"token":bundle("old",Some("refresh"))}).to_string();
        assert_eq!(
            resolve(&raw, 159, |_, _, _| unreachable!(), |_| unreachable!()).unwrap(),
            "old"
        );
        let saved = RefCell::new(String::new());
        let access = resolve(
            &raw,
            160,
            |id, base, refresh| {
                assert_eq!(
                    (id, base, refresh),
                    ("IvTest12345678", "https://github.test", "refresh")
                );
                Ok(bundle("new", None))
            },
            |value| {
                *saved.borrow_mut() = value.into();
                Ok(())
            },
        )
        .unwrap();
        let saved = saved.into_inner();
        assert_eq!(access, "new");
        assert_eq!(
            serde_json::from_str::<Value>(&saved).unwrap()["token"]["refresh_token"],
            "refresh"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&saved).unwrap()["obtained_at"],
            160
        );
        assert_eq!(
            resolve(&saved, 161, |_, _, _| unreachable!(), |_| unreachable!()).unwrap(),
            "new"
        );
    }

    #[test]
    fn malformed_and_expired_bundles_never_pass_json_to_a_provider() {
        let invalid = json!({"kind":"github_app","token":{}}).to_string();
        assert!(matches!(
            resolve(&invalid, 0, |_, _, _| unreachable!(), |_| unreachable!()),
            Err(GitHubCredentialError::Invalid(_))
        ));
        let expired =
            json!({"kind":"github_app","obtained_at":0,"token":bundle("old",None)}).to_string();
        assert!(matches!(
            resolve(&expired, 61, |_, _, _| unreachable!(), |_| unreachable!()),
            Err(GitHubCredentialError::Expired)
        ));
    }

    #[test]
    fn device_authorization_is_saved_as_a_reference_and_resolved_for_provider_reads() {
        let home = tempfile::tempdir().unwrap();
        let keys = KeyRegistry::new(home.path(), MemorySecrets::default());
        store_device_authorization(
            &keys,
            "github-app-test",
            "IvTest12345678",
            "https://github.com",
            &bundle("access", Some("refresh")),
            100,
        )
        .unwrap();
        let connection = ProviderConnection {
            id: "github-main".into(),
            provider: "github".into(),
            locator: "acme/repo".into(),
            name: None,
            default: false,
            settings: json!({"credential":{"secret":"github-app-test"}}),
            disabled: false,
        };
        let registry = ProviderConfigRegistry::new(home.path().join("providers.json"));
        registry.save(std::slice::from_ref(&connection)).unwrap();
        let read = ConnectionRead::capture(&registry, &connection, &keys).unwrap();
        assert_eq!(connection_access_token(&read, 159).unwrap(), "access");
        let stored: Value = serde_json::from_str(&keys.get("github-app-test").unwrap()).unwrap();
        assert_eq!(stored["client_id"], "IvTest12345678");
        assert_eq!(stored["obtained_at"], 100);
        // The web origin is recorded as non-secret metadata (HS2-16MYXN).
        assert_eq!(
            keys.list().unwrap()[0].site.as_deref(),
            Some("https://github.com")
        );
    }

    /// HS2-77WFZ4: Jira and GitLab pasted keys resolve through the credential resolver as
    /// static references, are audited without their value, and fail exactly as before.
    #[test]
    fn hs2_77wfz4_pasted_provider_keys_resolve_as_audited_static_references() {
        #[derive(Clone, Default)]
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock_or_recover().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let home = tempfile::tempdir().unwrap();
        let keys = KeyRegistry::new(home.path(), MemorySecrets::default());
        keys.set("synthetic-jira-key", "jira-pasted-value").unwrap();
        keys.set("synthetic-gitlab-key", r#"{"kind":"github_app"}"#)
            .unwrap();
        let registry = ProviderConfigRegistry::new(home.path().join("providers.json"));
        let connection = |provider: &str, secret: &str| ProviderConnection {
            id: format!("{provider}-main"),
            provider: provider.into(),
            locator: "SYN".into(),
            name: None,
            default: false,
            settings: json!({"credential":{"secret":secret}}),
            disabled: false,
        };
        let capture = Capture::default();
        let writer = capture.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let jira = connection("jira", "synthetic-jira-key");
            let read = ConnectionRead::capture(&registry, &jira, &keys).unwrap();
            assert_eq!(
                connection_access_token(&read, 0).unwrap(),
                "jira-pasted-value"
            );
            // A non-GitHub key is passed through verbatim, even when it looks like a bundle.
            let gitlab = connection("gitlab", "synthetic-gitlab-key");
            let read = ConnectionRead::capture(&registry, &gitlab, &keys).unwrap();
            assert_eq!(
                connection_access_token(&read, 0).unwrap(),
                r#"{"kind":"github_app"}"#
            );
            let missing = connection("gitlab", "synthetic-absent");
            let read = ConnectionRead::capture(&registry, &missing, &keys).unwrap();
            assert!(matches!(
                connection_access_token(&read, 0),
                Err(GitHubCredentialError::Secret(SecretError::NotFound(name)))
                    if name == "synthetic-absent"
            ));
            // The public-API path still refuses a non-GitHub source before any read.
            let read = ConnectionRead::capture(&registry, &jira, &keys).unwrap();
            assert!(matches!(
                public_connection_access_token(&read, 0),
                Err(GitHubCredentialError::Endpoint(EndpointError::Conflict))
            ));
        });
        let log = String::from_utf8(capture.0.lock_or_recover().clone()).unwrap();
        assert_eq!(log.matches("credential resolved").count(), 2, "{log}");
        assert_eq!(log.matches("credential not resolved").count(), 1, "{log}");
        assert!(
            log.contains("consumer=\"jira\"") && log.contains("consumer=\"gitlab\""),
            "{log}"
        );
        assert!(!log.contains("jira-pasted-value"), "{log}");
    }

    /// HS2-BTPA9Q: a device sign-in resolves as an audited `oauth_refresh` grant. A valid
    /// stored access token is reused without a write; a due one is refreshed and the whole
    /// bundle rewritten in one write, keeping its sign-in fields, taking every field of the
    /// refreshed token and `obtained_at = now`. A personal token resolves as `static`. No
    /// token value reaches the audit log.
    #[test]
    fn hs2_btpa9q_device_sign_in_resolves_as_an_audited_oauth_grant() {
        #[derive(Clone, Default)]
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock_or_recover().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        #[derive(Clone, Default)]
        struct Counting(MemorySecrets, Arc<std::sync::atomic::AtomicUsize>);
        impl SecretStore for Counting {
            fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
                self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.0.set(account, secret)
            }
            fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
                self.0.get(account)
            }
            fn delete(&self, account: &str) -> Result<bool, SecretError> {
                self.0.delete(account)
            }
        }
        let home = tempfile::tempdir().unwrap();
        let secrets = Counting::default();
        let keys = KeyRegistry::new(home.path(), secrets.clone());
        store_device_authorization(
            &keys,
            "synthetic-device",
            "IvTest12345678",
            "https://github.com",
            &bundle("access-stored", Some("refresh-stored")),
            100,
        )
        .unwrap();
        keys.set("synthetic-personal", "personal-value").unwrap();
        let writes = || secrets.1.load(std::sync::atomic::Ordering::SeqCst);
        let before = writes();
        let registry = ProviderConfigRegistry::new(home.path().join("providers.json"));
        let connection = |secret: &str| ProviderConnection {
            id: format!("github-{secret}"),
            provider: "github".into(),
            locator: "synthetic/repo".into(),
            name: None,
            default: false,
            settings: json!({"credential":{"secret":secret}}),
            disabled: false,
        };
        let device = connection("synthetic-device");
        let personal = connection("synthetic-personal");
        registry.save(&[device.clone(), personal.clone()]).unwrap();
        let capture = Capture::default();
        let writer = capture.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let read = ConnectionRead::capture(&registry, &device, &keys).unwrap();
            assert_eq!(
                connection_token_with(&read, 159, None, |_, _, _| unreachable!("not due")).unwrap(),
                "access-stored"
            );
            assert_eq!(writes(), before, "a reused token writes nothing");
            let refreshed = GitHubTokenBundle {
                access_token: "access-minted".into(),
                refresh_token: None,
                expires_in: Some(28_800),
                refresh_token_expires_in: Some(15_897_600),
                token_type: Some("bearer".into()),
                scope: Some(String::new()),
            };
            let read = ConnectionRead::capture(&registry, &device, &keys).unwrap();
            assert_eq!(
                connection_token_with(&read, 1000, None, |id, base, refresh| {
                    assert_eq!(
                        (id, base, refresh),
                        ("IvTest12345678", "https://github.com", "refresh-stored")
                    );
                    Ok(refreshed.clone())
                })
                .unwrap(),
                "access-minted"
            );
            assert_eq!(writes(), before + 1, "one write per refresh");
            let read = ConnectionRead::capture(&registry, &personal, &keys).unwrap();
            assert_eq!(
                connection_token_with(&read, 1000, None, |_, _, _| unreachable!("a PAT")).unwrap(),
                "personal-value"
            );
        });
        let stored: Value = serde_json::from_str(&keys.get("synthetic-device").unwrap()).unwrap();
        let expected_token = GitHubTokenBundle {
            refresh_token: Some("refresh-stored".into()),
            ..GitHubTokenBundle {
                access_token: "access-minted".into(),
                refresh_token: None,
                expires_in: Some(28_800),
                refresh_token_expires_in: Some(15_897_600),
                token_type: Some("bearer".into()),
                scope: Some(String::new()),
            }
        };
        assert_eq!(
            stored,
            json!({"kind":"github_app","client_id":"IvTest12345678","web_base":"https://github.com","obtained_at":1000,"token":expected_token})
        );
        let log = String::from_utf8(capture.0.lock_or_recover().clone()).unwrap();
        assert_eq!(log.matches("credential resolved").count(), 3, "{log}");
        for expected in [
            "strategy=\"oauth_refresh\"",
            "outcome=\"persisted\"",
            "outcome=\"refreshed\"",
            "strategy=\"static\"",
            "consumer=\"github\"",
            "synthetic-device",
        ] {
            assert!(log.contains(expected), "{expected}: {log}");
        }
        for secret in [
            "access-stored",
            "refresh-stored",
            "access-minted",
            "personal-value",
        ] {
            assert!(!log.contains(secret), "{log}");
        }
    }

    #[test]
    fn sign_ins_stored_before_sites_existed_are_backfilled_once() {
        let home = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::default();
        let keys = KeyRegistry::new(home.path(), secrets.clone());
        // A pre-HS2-16MYXN Enterprise sign-in: bundle in the keychain, no site in keys.json.
        keys.set(
            "github-app-old",
            &json!({"kind":"github_app","client_id":"IvTest12345678","web_base":"https://ghe.corp.test/","obtained_at":1,"token":bundle("a",None)}).to_string(),
        )
        .unwrap();
        // A plain key and a managed-looking name whose bundle is not a sign-in stay site-less.
        keys.set("anthropic", "sk-test").unwrap();
        keys.set("github-app-broken", "not json").unwrap();
        let listed = credentials_with_sites(&keys).unwrap();
        let sites = listed
            .iter()
            .map(|key| (key.provider.as_str(), key.site.as_deref()))
            .collect::<Vec<_>>();
        assert_eq!(
            sites,
            [
                ("anthropic", None),
                ("github-app-broken", None),
                ("github-app-old", Some("https://ghe.corp.test")),
            ]
        );
        // Recorded on disk, so the next listing reads no keychain entry for it.
        secrets.0.lock_or_recover().remove("github-app-old");
        let again = credentials_with_sites(&keys).unwrap();
        assert_eq!(again[2].site.as_deref(), Some("https://ghe.corp.test"));
    }
}
