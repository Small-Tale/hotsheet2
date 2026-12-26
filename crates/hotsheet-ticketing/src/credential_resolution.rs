//! One credential contract for every consumer (HS2-TVWKMS).
//!
//! A consumer (a ticket provider, a live test tier, a future egress proxy for cloud workers)
//! asks a [`Resolver`] for a credential by opaque [`CredentialRef`] and gets back a value with
//! an expiry. It never learns how the value was sourced, and it must ask again once the value
//! expires: the resolver caches no value past its TTL. Each reference names a [`Strategy`]:
//!
//! - [`Strategy::Static`]: a pasted key kept in the [`SecretStore`] (today's keychain keys).
//!   It does not expire, but is re-read after [`STATIC_TTL`] so a replaced key takes effect.
//! - [`Strategy::VaultRead`]: a value read from a secret vault (an automation vault or a
//!   service account), re-read after the vault's own TTL.
//! - [`Strategy::OAuthRefresh`]: a persisted [`Grant`] (refresh token, access token and its
//!   expiry) kept in a [`GrantStore`] (HS2-BTPA9Q). A persisted access token that is still
//!   valid is returned as is, so short-lived processes reuse it; otherwise a new one is minted
//!   through a [`TokenEndpoint`] and saved together with the rotated (or previous) refresh
//!   token in one write before it is returned. Refreshes of one grant are serialized within
//!   the process. A revoked grant purges the cache and fails explicitly.
//!
//! A provider instance declares the strategies it supports ([`Capabilities`]); asking for any
//! other fails with [`CredentialError::Unsupported`] rather than falling back. Every
//! resolution emits one `tracing` audit event naming the reference, strategy, consumer and
//! outcome, never the value.
//!
//! Consumers (HS2-77WFZ4): pasted provider keys read through the [`KeyRegistry`] (Jira,
//! GitLab and installed-source credential references) resolve as [`Strategy::Static`]
//! references through [`resolve_registry_key`], and each provider kind declares its
//! strategies in [`provider_capabilities`]. GitHub's device sign-in bundle is a
//! [`GrantStore`] resolved through [`resolve_grant`] (HS2-BTPA9Q, `docs/04` §4.7.1).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, Mutex};

use hotsheet_sync::LockExt;
use hotsheet_sync::secret::SecretString;

use crate::provider_kind::ProviderKind;
use crate::secrets::{KeyRegistry, SecretError, SecretStore};

/// A static value is re-read after this many seconds.
pub const STATIC_TTL: i64 = 300;
/// A cached value is treated as expired this many seconds early, so a consumer never
/// receives a token that expires while its request is in flight.
pub const EXPIRY_MARGIN: i64 = 30;

/// An opaque name for a credential. Consumers hold only this.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CredentialRef(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Strategy {
    Static,
    VaultRead,
    OAuthRefresh,
}

impl Strategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Strategy::Static => "static",
            Strategy::VaultRead => "vault_read",
            Strategy::OAuthRefresh => "oauth_refresh",
        }
    }
}

/// The strategies one provider instance supports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities(pub BTreeSet<Strategy>);

impl Capabilities {
    pub fn of(strategies: &[Strategy]) -> Self {
        Self(strategies.iter().copied().collect())
    }
}

/// A resolved credential: use `value` only until `expires_at` (Unix seconds).
#[derive(Clone, PartialEq, Eq)]
pub struct Resolved {
    pub value: String,
    pub expires_at: i64,
}

impl std::fmt::Debug for Resolved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolved")
            .field("value", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CredentialError {
    #[error("credential reference {0} is not registered")]
    Unknown(String),
    #[error("this provider does not support the {strategy} credential strategy")]
    Unsupported { strategy: &'static str },
    #[error("credential {0} has no stored value")]
    Missing(String),
    #[error("the grant behind credential {0} was revoked; sign in again")]
    Revoked(String),
    #[error("credential {0} expired and has no refresh token; sign in again")]
    Expired(String),
    #[error("credential source failed: {0}")]
    Source(String),
}

impl From<SecretError> for CredentialError {
    fn from(error: SecretError) -> Self {
        CredentialError::Source(error.to_string())
    }
}

/// Wall-clock seconds, swappable in tests.
pub trait Clock: Send + Sync {
    fn now(&self) -> i64;
}

/// The system clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        time::OffsetDateTime::now_utc().unix_timestamp()
    }
}

/// What a token endpoint returns for a refresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MintedToken {
    pub access_token: SecretString,
    /// Seconds the access token stays valid; `None` when it does not expire.
    pub expires_in: Option<i64>,
    /// A rotated refresh token, when the provider rotates them.
    pub refresh_token: Option<SecretString>,
    /// Non-secret provider fields (token type, scope) persisted with the grant.
    pub details: serde_json::Map<String, serde_json::Value>,
}

/// A persisted OAuth grant (HS2-BTPA9Q): what a [`GrantStore`] keeps between processes.
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Grant {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<SecretString>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<SecretString>,
    /// Unix seconds after which `access_token` is invalid; `None` when it does not expire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Non-secret provider fields kept with the grant.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub details: serde_json::Map<String, serde_json::Value>,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at", &self.expires_at)
            .field("details", &self.details)
            .finish()
    }
}

impl Grant {
    /// The persisted access token, when it is still valid `margin` seconds from `now`.
    fn usable(&self, now: i64, margin: i64) -> Option<Resolved> {
        let access = self.access_token.as_ref()?;
        let fresh = self
            .expires_at
            .is_none_or(|at| now < at.saturating_sub(margin));
        fresh.then(|| Resolved {
            value: access.expose().to_owned(),
            expires_at: self.expires_at.unwrap_or(i64::MAX),
        })
    }
}

/// Where an [`Strategy::OAuthRefresh`] grant persists (HS2-BTPA9Q). A store bound to a
/// reviewed read (GitHub's `ConnectionRead`) re-checks it in `before_refresh` and `save`.
pub trait GrantStore {
    /// The persisted grant, or `None` when nothing is stored.
    fn load(&self) -> Result<Option<Grant>, CredentialError>;
    /// Read the grant again after taking the refresh lock, since another caller may have
    /// refreshed it meanwhile. Defaults to [`GrantStore::load`].
    fn reload(&self) -> Result<Option<Grant>, CredentialError> {
        self.load()
    }
    /// Persist the minted access token, its expiry and the refresh token in one write.
    fn save(&self, grant: &Grant) -> Result<(), CredentialError>;
    /// Runs right before the token endpoint is called; an error stops the refresh.
    fn before_refresh(&self) -> Result<(), CredentialError> {
        Ok(())
    }
    /// Seconds before expiry at which a persisted access token is refreshed.
    fn refresh_margin(&self) -> i64 {
        EXPIRY_MARGIN
    }
    /// Identifies the grant, so refreshes of one grant are serialized within the process.
    fn lock_key(&self) -> String;
}

/// A [`GrantStore`] keeping the grant as JSON in one [`SecretStore`] account, for providers
/// whose sign-in stores nothing else. The Jira (HS2-HP35HT) and GitLab (HS2-TQJBTF) sign-ins
/// keep their app and site with the grant in their own bundles (`hotsheet_extsync::jira_oauth`,
/// `hotsheet_extsync::gitlab_oauth`). A value that is not a JSON object is read as a bare
/// refresh token.
pub struct SecretGrant<S> {
    secrets: S,
    account: String,
}

impl<S: SecretStore> SecretGrant<S> {
    pub fn new(secrets: S, account: impl Into<String>) -> Self {
        Self {
            secrets,
            account: account.into(),
        }
    }
}

impl<S: SecretStore> GrantStore for SecretGrant<S> {
    fn load(&self) -> Result<Option<Grant>, CredentialError> {
        let Some(raw) = self.secrets.get(&self.account)? else {
            return Ok(None);
        };
        if raw.trim_start().starts_with('{') {
            return serde_json::from_str(&raw).map(Some).map_err(|error| {
                CredentialError::Source(format!("stored grant is invalid: {error}"))
            });
        }
        Ok(Some(Grant {
            refresh_token: Some(raw.into()),
            ..Grant::default()
        }))
    }

    fn save(&self, grant: &Grant) -> Result<(), CredentialError> {
        let raw = serde_json::to_string(grant)
            .map_err(|error| CredentialError::Source(error.to_string()))?;
        Ok(self.secrets.set(&self.account, &raw)?)
    }

    fn lock_key(&self) -> String {
        format!("secret-grant:{}", self.account)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndpointError {
    /// The refresh token was revoked or expired: only a new sign-in helps.
    Revoked,
    /// Anything else (network, server error); the stored grant is kept.
    Failed(String),
}

/// Mints access tokens from a refresh token (one provider's OAuth token endpoint).
pub trait TokenEndpoint {
    fn refresh(&self, refresh_token: &str) -> Result<MintedToken, EndpointError>;
}

/// Reads a value and its TTL from a secret vault.
pub trait Vault: Send + Sync {
    fn read(&self, item: &str) -> Result<Option<(String, i64)>, String>;
}

/// A [`Vault`] over process environment variables, the way `op run` injects the local live
/// tiers' secrets (HS2-77WFZ4, HS2-JMPW92). An item is a variable name; its value is re-read
/// after [`STATIC_TTL`].
#[derive(Clone, Copy, Debug, Default)]
pub struct EnvironmentVault;

impl Vault for EnvironmentVault {
    fn read(&self, item: &str) -> Result<Option<(String, i64)>, String> {
        match std::env::var(item) {
            Ok(value) => Ok(Some((value, STATIC_TTL))),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                Err(format!("environment variable {item} is not valid Unicode"))
            }
        }
    }
}

/// How one reference is sourced.
pub enum Source {
    /// A key in the secret store under this account.
    Static { account: String },
    /// A vault item.
    VaultRead { vault: Box<dyn Vault>, item: String },
    /// A persisted grant, refreshed through `endpoint` when its access token is due.
    OAuthRefresh {
        grant: Box<dyn GrantStore + Send + Sync>,
        endpoint: Box<dyn TokenEndpoint + Send + Sync>,
    },
}

impl Source {
    fn strategy(&self) -> Strategy {
        match self {
            Source::Static { .. } => Strategy::Static,
            Source::VaultRead { .. } => Strategy::VaultRead,
            Source::OAuthRefresh { .. } => Strategy::OAuthRefresh,
        }
    }
}

struct Entry {
    source: Source,
    capabilities: Capabilities,
}

/// Resolves references through their sources, caching each value until its expiry.
pub struct Resolver<S: SecretStore> {
    secrets: S,
    clock: Box<dyn Clock>,
    entries: HashMap<CredentialRef, Entry>,
    cache: Mutex<HashMap<CredentialRef, Resolved>>,
}

impl<S: SecretStore> Resolver<S> {
    pub fn new(secrets: S, clock: Box<dyn Clock>) -> Self {
        Self {
            secrets,
            clock,
            entries: HashMap::new(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Register a reference with its source and the owning provider's capabilities.
    pub fn register(
        &mut self,
        reference: CredentialRef,
        source: Source,
        capabilities: Capabilities,
    ) {
        self.cache_lock().remove(&reference);
        self.entries.insert(
            reference,
            Entry {
                source,
                capabilities,
            },
        );
    }

    fn cache_lock(&self) -> std::sync::MutexGuard<'_, HashMap<CredentialRef, Resolved>> {
        self.cache.lock_or_recover()
    }

    /// Forget any cached value, so the next resolve reads the source again.
    pub fn invalidate(&self, reference: &CredentialRef) {
        self.cache_lock().remove(reference);
    }

    /// Resolve `reference` for `consumer` (named in the audit event only).
    pub fn resolve(
        &self,
        reference: &CredentialRef,
        consumer: &str,
    ) -> Result<Resolved, CredentialError> {
        let Some(entry) = self.entries.get(reference) else {
            return Err(CredentialError::Unknown(reference.0.clone()));
        };
        let strategy = entry.source.strategy();
        let now = self.clock.now();
        let outcome = gate(&entry.capabilities, strategy).and_then(|()| {
            let cached = self
                .cache_lock()
                .get(reference)
                .filter(|resolved| now < resolved.expires_at.saturating_sub(EXPIRY_MARGIN))
                .cloned();
            match cached {
                Some(resolved) => Ok((resolved, "cached")),
                None => self
                    .fetch(reference, &entry.source, now)
                    .map(|(resolved, how)| {
                        self.cache_lock()
                            .insert(reference.clone(), resolved.clone());
                        (resolved, how)
                    }),
            }
        });
        if matches!(outcome, Err(CredentialError::Revoked(_))) {
            self.invalidate(reference);
        }
        audit(reference, strategy, consumer, outcome)
    }

    fn fetch(
        &self,
        reference: &CredentialRef,
        source: &Source,
        now: i64,
    ) -> Result<(Resolved, &'static str), CredentialError> {
        match source {
            Source::Static { account } => {
                let value = self
                    .secrets
                    .get(account)?
                    .ok_or_else(|| CredentialError::Missing(reference.0.clone()))?;
                Ok((
                    Resolved {
                        value,
                        expires_at: now + STATIC_TTL,
                    },
                    "fetched",
                ))
            }
            Source::VaultRead { vault, item } => {
                let (value, ttl) = vault
                    .read(item)
                    .map_err(CredentialError::Source)?
                    .ok_or_else(|| CredentialError::Missing(reference.0.clone()))?;
                Ok((
                    Resolved {
                        value,
                        expires_at: now + ttl.max(0),
                    },
                    "fetched",
                ))
            }
            Source::OAuthRefresh { grant, endpoint } => {
                fetch_grant(reference, &**grant, &**endpoint, now)
            }
        }
    }
}

fn gate(capabilities: &Capabilities, strategy: Strategy) -> Result<(), CredentialError> {
    if capabilities.0.contains(&strategy) {
        Ok(())
    } else {
        Err(CredentialError::Unsupported {
            strategy: strategy.as_str(),
        })
    }
}

/// Emit the one audit event for a resolution, never with its value.
fn audit(
    reference: &CredentialRef,
    strategy: Strategy,
    consumer: &str,
    outcome: Result<(Resolved, &'static str), CredentialError>,
) -> Result<Resolved, CredentialError> {
    match &outcome {
        Ok((resolved, how)) => tracing::info!(
            target: "hotsheet::credentials",
            reference = reference.0.as_str(),
            strategy = strategy.as_str(),
            consumer,
            outcome = *how,
            expires_at = resolved.expires_at,
            "credential resolved"
        ),
        Err(error) => tracing::warn!(
            target: "hotsheet::credentials",
            reference = reference.0.as_str(),
            strategy = strategy.as_str(),
            consumer,
            outcome = "refused",
            %error,
            "credential not resolved"
        ),
    }
    outcome.map(|(resolved, _)| resolved)
}

/// Process-wide locks serializing refreshes of one grant (HS2-BTPA9Q), keyed by
/// [`GrantStore::lock_key`]; one small entry per grant refreshed in this process.
static REFRESH_LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn refresh_lock(key: String) -> Arc<Mutex<()>> {
    REFRESH_LOCKS
        .lock_or_recover()
        .entry(key)
        .or_default()
        .clone()
}

/// The persisted-grant algorithm (HS2-BTPA9Q): reuse a valid persisted access token; else,
/// under the grant's refresh lock, read the grant again, mint, and save the new access token
/// with the rotated (or previous) refresh token in one write before returning it.
fn fetch_grant(
    reference: &CredentialRef,
    store: &dyn GrantStore,
    endpoint: &dyn TokenEndpoint,
    now: i64,
) -> Result<(Resolved, &'static str), CredentialError> {
    let margin = store.refresh_margin();
    let missing = || CredentialError::Missing(reference.0.clone());
    let grant = store.load()?.ok_or_else(missing)?;
    if let Some(resolved) = grant.usable(now, margin) {
        return Ok((resolved, "persisted"));
    }
    let lock = refresh_lock(store.lock_key());
    let _refreshing = lock.lock_or_recover();
    // Another caller may have refreshed while this one waited for the lock.
    let grant = store.reload()?.ok_or_else(missing)?;
    if let Some(resolved) = grant.usable(now, margin) {
        return Ok((resolved, "persisted"));
    }
    let Some(refresh) = grant.refresh_token else {
        return Err(CredentialError::Expired(reference.0.clone()));
    };
    store.before_refresh()?;
    let minted = endpoint
        .refresh(refresh.expose())
        .map_err(|error| match error {
            EndpointError::Revoked => CredentialError::Revoked(reference.0.clone()),
            EndpointError::Failed(reason) => CredentialError::Source(reason),
        })?;
    let expires_at = minted
        .expires_in
        .map(|seconds| now.saturating_add(seconds.max(0)));
    let value = minted.access_token.expose().to_owned();
    let next = Grant {
        refresh_token: minted.refresh_token.or(Some(refresh)),
        access_token: Some(minted.access_token),
        expires_at,
        details: minted.details,
    };
    // One write holds the access token and the refresh token that goes with it, so a crash
    // never strands a rotated refresh token in memory only.
    store.save(&next)?;
    Ok((
        Resolved {
            value,
            expires_at: expires_at.unwrap_or(i64::MAX),
        },
        "refreshed",
    ))
}

/// Resolve one persisted grant once, without a cache (HS2-BTPA9Q): the capability gate, the
/// [`Strategy::OAuthRefresh`] grant algorithm and the audit event. For consumers whose store
/// and endpoint borrow request state (GitHub's reviewed connection read).
pub fn resolve_grant(
    reference: &CredentialRef,
    store: &dyn GrantStore,
    endpoint: &dyn TokenEndpoint,
    capabilities: &Capabilities,
    now: i64,
    consumer: &str,
) -> Result<Resolved, CredentialError> {
    let strategy = Strategy::OAuthRefresh;
    let outcome =
        gate(capabilities, strategy).and_then(|()| fetch_grant(reference, store, endpoint, now));
    audit(reference, strategy, consumer, outcome)
}

/// A clock fixed at one instant, for a one-read resolution at a caller-supplied time.
pub struct FixedClock(pub i64);

impl Clock for FixedClock {
    fn now(&self) -> i64 {
        self.0
    }
}

/// The credential strategies each provider kind supports (HS2-77WFZ4). GitHub accepts a
/// pasted token or a device sign-in whose access token is minted from a refresh token; Jira
/// accepts a pasted API token or an Atlassian OAuth 2.0 (3LO) sign-in (HS2-HP35HT), and GitLab
/// a pasted access token or a GitLab OAuth sign-in (HS2-TQJBTF). Installed-source kinds accept
/// pasted keys only.
pub fn provider_capabilities(provider: &str) -> Capabilities {
    match ProviderKind::from_name(provider) {
        ProviderKind::GitHub | ProviderKind::Jira | ProviderKind::GitLab => {
            Capabilities::of(&[Strategy::Static, Strategy::OAuthRefresh])
        }
        _ => Capabilities::of(&[Strategy::Static]),
    }
}

/// How a registry key is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryRead {
    /// [`KeyRegistry::get`]: an explicit `HOTSHEET_API_KEY_*` override wins over the stored value.
    WithEnvironment,
    /// [`KeyRegistry::get_exact`]: the stored value only (package-bound credentials).
    Exact,
}

/// Why a registry key did not resolve. A storage failure keeps its original [`SecretError`],
/// so callers render it exactly as they did before the key went through the resolver.
#[derive(Debug, thiserror::Error)]
pub enum KeyReadError {
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error(transparent)]
    Credential(#[from] CredentialError),
}

/// Resolve the pasted key `name` as a [`Strategy::Static`] reference for a `provider` kind,
/// emitting the resolver's audit event for `consumer` (HS2-77WFZ4).
///
/// The resolver lives for this one read, so a replaced key takes effect on the next read
/// exactly as a direct registry read did; no value is cached across reads. A missing key
/// fails as [`SecretError::NotFound`] and any other storage failure is returned unchanged;
/// a provider whose declared strategies exclude `static` fails as
/// [`CredentialError::Unsupported`] without reading the store.
pub fn resolve_registry_key<S: SecretStore>(
    keys: &KeyRegistry<S>,
    read: RegistryRead,
    provider: &str,
    name: &str,
    consumer: &str,
) -> Result<String, KeyReadError> {
    resolve_key_with(keys, read, provider_capabilities(provider), name, consumer)
}

fn resolve_key_with<S: SecretStore>(
    keys: &KeyRegistry<S>,
    read: RegistryRead,
    capabilities: Capabilities,
    name: &str,
    consumer: &str,
) -> Result<String, KeyReadError> {
    let failure = Mutex::new(None);
    let mut resolver = Resolver::new(
        RegistryReads {
            keys,
            read,
            failure: &failure,
        },
        Box::new(SystemClock),
    );
    let reference = CredentialRef(name.to_owned());
    resolver.register(
        reference.clone(),
        Source::Static {
            account: name.to_owned(),
        },
        capabilities,
    );
    let resolved = resolver.resolve(&reference, consumer);
    drop(resolver);
    match resolved {
        Ok(resolved) => Ok(resolved.value),
        Err(CredentialError::Missing(_)) => Err(SecretError::NotFound(name.to_owned()).into()),
        Err(error) => Err(match failure.lock_or_recover().take() {
            Some(original) => original.into(),
            None => error.into(),
        }),
    }
}

#[cfg(test)]
#[path = "credential_resolution/registry_tests.rs"]
mod registry_tests;

#[cfg(test)]
#[path = "credential_resolution/grant_tests.rs"]
mod grant_tests;

/// A read-only [`SecretStore`] view of a [`KeyRegistry`] for one static resolution. A storage
/// failure is kept aside so [`resolve_registry_key`] can return it with its original type.
struct RegistryReads<'a, S> {
    keys: &'a KeyRegistry<S>,
    read: RegistryRead,
    failure: &'a Mutex<Option<SecretError>>,
}

impl<S: SecretStore> SecretStore for RegistryReads<'_, S> {
    fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable(
            "a static credential read never writes".into(),
        ))
    }

    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        let value = match self.read {
            RegistryRead::WithEnvironment => self.keys.get(account),
            RegistryRead::Exact => self.keys.get_exact(account),
        };
        match value {
            Ok(value) => Ok(Some(value)),
            Err(SecretError::NotFound(_)) => Ok(None),
            Err(error) => {
                let shown = SecretError::Backend(error.to_string());
                *self.failure.lock_or_recover() = Some(error);
                Err(shown)
            }
        }
    }

    fn delete(&self, _: &str) -> Result<bool, SecretError> {
        Err(SecretError::Unavailable(
            "a static credential read never deletes".into(),
        ))
    }
}

/// Reusable fakes for consumers' tests (Jira and GitLab OAuth, live tiers).
pub mod fixtures {
    use std::collections::{HashMap, VecDeque};
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    use hotsheet_sync::LockExt;

    use super::{Clock, EndpointError, MintedToken, TokenEndpoint, Vault};
    use crate::secrets::{SecretError, SecretStore};

    /// A clock a test moves by hand.
    #[derive(Clone, Default)]
    pub struct FakeClock(pub Arc<AtomicI64>);

    impl FakeClock {
        pub fn at(now: i64) -> Self {
            Self(Arc::new(AtomicI64::new(now)))
        }
        pub fn advance(&self, seconds: i64) {
            self.0.fetch_add(seconds, Ordering::SeqCst);
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    /// A token endpoint that answers scripted results in order and records each refresh token it saw.
    #[derive(Clone, Default)]
    pub struct FakeTokenEndpoint {
        pub answers: Arc<Mutex<VecDeque<Result<MintedToken, EndpointError>>>>,
        pub seen: Arc<Mutex<Vec<String>>>,
        pub calls: Arc<AtomicUsize>,
    }

    impl FakeTokenEndpoint {
        pub fn answer(&self, result: Result<MintedToken, EndpointError>) {
            self.answers.lock_or_recover().push_back(result);
        }
    }

    impl TokenEndpoint for FakeTokenEndpoint {
        fn refresh(&self, refresh_token: &str) -> Result<MintedToken, EndpointError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.seen.lock_or_recover().push(refresh_token.to_owned());
            self.answers
                .lock_or_recover()
                .pop_front()
                .unwrap_or_else(|| Err(EndpointError::Failed("no scripted answer".into())))
        }
    }

    /// A vault with fixed items.
    #[derive(Clone, Default)]
    pub struct FakeVault(pub Arc<Mutex<HashMap<String, (String, i64)>>>);

    impl Vault for FakeVault {
        fn read(&self, item: &str) -> Result<Option<(String, i64)>, String> {
            Ok(self.0.lock_or_recover().get(item).cloned())
        }
    }

    /// An in-memory secret store.
    #[derive(Clone, Default)]
    pub struct MemorySecrets(pub Arc<Mutex<HashMap<String, String>>>);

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
}

#[cfg(test)]
mod tests {
    use hotsheet_sync::LockExt;

    use super::fixtures::{FakeClock, FakeTokenEndpoint, FakeVault, MemorySecrets};
    use super::*;

    const T0: i64 = 1_800_000_000;

    fn minted(access: &str, expires_in: i64, refresh: Option<&str>) -> MintedToken {
        MintedToken {
            access_token: access.into(),
            expires_in: Some(expires_in),
            refresh_token: refresh.map(SecretString::from),
            details: serde_json::Map::new(),
        }
    }

    fn stored_refresh(secrets: &MemorySecrets) -> Option<String> {
        SecretGrant::new(secrets.clone(), "jira:synthetic")
            .load()
            .unwrap()
            .and_then(|grant| grant.refresh_token)
            .map(SecretString::into_inner)
    }

    fn oauth() -> (
        Resolver<MemorySecrets>,
        FakeClock,
        FakeTokenEndpoint,
        MemorySecrets,
        CredentialRef,
    ) {
        let clock = FakeClock::at(T0);
        let secrets = MemorySecrets::default();
        // A bare refresh token, as a sign-in that stored nothing else leaves it.
        secrets.set("jira:synthetic", "refresh-1").unwrap();
        let endpoint = FakeTokenEndpoint::default();
        let mut resolver = Resolver::new(secrets.clone(), Box::new(clock.clone()));
        let reference = CredentialRef("jira-synthetic".into());
        resolver.register(
            reference.clone(),
            Source::OAuthRefresh {
                grant: Box::new(SecretGrant::new(secrets.clone(), "jira:synthetic")),
                endpoint: Box::new(endpoint.clone()),
            },
            Capabilities::of(&[Strategy::OAuthRefresh]),
        );
        (resolver, clock, endpoint, secrets, reference)
    }

    /// fresh → cached → expired → refreshed (rotated) → revoked → transient failure.
    #[test]
    fn hs2_tvwkms_oauth_refresh_walks_the_transition_matrix() {
        let (resolver, clock, endpoint, secrets, reference) = oauth();
        let calls = || endpoint.calls.load(std::sync::atomic::Ordering::SeqCst);
        // Fresh: one mint.
        endpoint.answer(Ok(minted("access-1", 600, None)));
        let first = resolver.resolve(&reference, "test-consumer").unwrap();
        assert_eq!(first.value, "access-1");
        assert_eq!(first.expires_at, T0 + 600);
        assert_eq!(calls(), 1);
        // Cached: no mint until the safety margin before expiry.
        clock.advance(600 - EXPIRY_MARGIN - 1);
        assert_eq!(
            resolver.resolve(&reference, "test-consumer").unwrap().value,
            "access-1"
        );
        assert_eq!(calls(), 1);
        // Expired (inside the margin): mint again; the rotated refresh token is stored.
        clock.advance(1);
        endpoint.answer(Ok(minted("access-2", 600, Some("refresh-2"))));
        assert_eq!(
            resolver.resolve(&reference, "test-consumer").unwrap().value,
            "access-2"
        );
        assert_eq!(calls(), 2);
        assert_eq!(stored_refresh(&secrets).as_deref(), Some("refresh-2"));
        // The next refresh uses the rotated token.
        clock.advance(600);
        endpoint.answer(Ok(minted("access-3", 600, Some("refresh-2"))));
        resolver.resolve(&reference, "test-consumer").unwrap();
        assert_eq!(
            *endpoint.seen.lock_or_recover(),
            ["refresh-1", "refresh-1", "refresh-2"]
        );
        // Revoked: explicit error, and the cached token is gone.
        clock.advance(600);
        endpoint.answer(Err(EndpointError::Revoked));
        assert_eq!(
            resolver.resolve(&reference, "test-consumer"),
            Err(CredentialError::Revoked("jira-synthetic".into()))
        );
        // A transient failure keeps the stored grant.
        endpoint.answer(Err(EndpointError::Failed("timeout".into())));
        assert!(matches!(
            resolver.resolve(&reference, "test-consumer"),
            Err(CredentialError::Source(_))
        ));
        assert_eq!(stored_refresh(&secrets).as_deref(), Some("refresh-2"));
    }

    #[test]
    fn hs2_tvwkms_static_and_vault_values_expire_and_are_reread() {
        let clock = FakeClock::at(T0);
        let secrets = MemorySecrets::default();
        secrets.set("gitlab:pasted", "key-1").unwrap();
        let vault = FakeVault::default();
        vault
            .0
            .lock_or_recover()
            .insert("ci/token".into(), ("vault-1".into(), 120));
        let mut resolver = Resolver::new(secrets.clone(), Box::new(clock.clone()));
        let pasted = CredentialRef("gitlab-pasted".into());
        let vaulted = CredentialRef("ci-token".into());
        resolver.register(
            pasted.clone(),
            Source::Static {
                account: "gitlab:pasted".into(),
            },
            Capabilities::of(&[Strategy::Static]),
        );
        resolver.register(
            vaulted.clone(),
            Source::VaultRead {
                vault: Box::new(vault.clone()),
                item: "ci/token".into(),
            },
            Capabilities::of(&[Strategy::VaultRead]),
        );
        assert_eq!(
            resolver.resolve(&pasted, "c").unwrap(),
            Resolved {
                value: "key-1".into(),
                expires_at: T0 + STATIC_TTL
            }
        );
        assert_eq!(
            resolver.resolve(&vaulted, "c").unwrap().expires_at,
            T0 + 120
        );
        // A replaced key and a rotated vault item are picked up once the cache expires.
        secrets.set("gitlab:pasted", "key-2").unwrap();
        vault
            .0
            .lock_or_recover()
            .insert("ci/token".into(), ("vault-2".into(), 120));
        assert_eq!(resolver.resolve(&pasted, "c").unwrap().value, "key-1");
        clock.advance(STATIC_TTL);
        assert_eq!(resolver.resolve(&pasted, "c").unwrap().value, "key-2");
        assert_eq!(resolver.resolve(&vaulted, "c").unwrap().value, "vault-2");
        // An explicit invalidation re-reads at once.
        secrets.set("gitlab:pasted", "key-3").unwrap();
        resolver.invalidate(&pasted);
        assert_eq!(resolver.resolve(&pasted, "c").unwrap().value, "key-3");
        // A missing value is explicit.
        secrets.delete("gitlab:pasted").unwrap();
        resolver.invalidate(&pasted);
        assert_eq!(
            resolver.resolve(&pasted, "c"),
            Err(CredentialError::Missing("gitlab-pasted".into()))
        );
    }

    #[test]
    fn hs2_tvwkms_unsupported_and_unknown_references_fail_explicitly() {
        let clock = FakeClock::at(T0);
        let secrets = MemorySecrets::default();
        secrets.set("legacy", "k").unwrap();
        let mut resolver = Resolver::new(secrets, Box::new(clock));
        let reference = CredentialRef("legacy".into());
        // A provider that only supports OAuth refuses a static source rather than using it.
        resolver.register(
            reference.clone(),
            Source::Static {
                account: "legacy".into(),
            },
            Capabilities::of(&[Strategy::OAuthRefresh]),
        );
        assert_eq!(
            resolver.resolve(&reference, "c"),
            Err(CredentialError::Unsupported { strategy: "static" })
        );
        assert_eq!(
            resolver.resolve(&CredentialRef("nope".into()), "c"),
            Err(CredentialError::Unknown("nope".into()))
        );
    }

    /// Every resolution leaves one audit event naming reference, strategy, consumer and
    /// outcome; neither the access token nor the refresh token ever appears.
    #[test]
    fn hs2_tvwkms_audit_events_name_the_resolution_but_never_the_value() {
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
        let capture = Capture::default();
        let writer = capture.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        let (resolver, _clock, endpoint, _secrets, reference) = oauth();
        endpoint.answer(Ok(minted("access-secret", 600, Some("refresh-secret"))));
        tracing::subscriber::with_default(subscriber, || {
            resolver.resolve(&reference, "jira-provider").unwrap();
            resolver.resolve(&reference, "jira-provider").unwrap();
        });
        let log = String::from_utf8(capture.0.lock_or_recover().clone()).unwrap();
        assert_eq!(log.matches("credential resolved").count(), 2, "{log}");
        assert!(
            log.contains("jira-synthetic") && log.contains("oauth_refresh"),
            "{log}"
        );
        assert!(
            log.contains("jira-provider") && log.contains("refreshed") && log.contains("cached"),
            "{log}"
        );
        assert!(
            !log.contains("access-secret") && !log.contains("refresh-secret"),
            "{log}"
        );
        assert!(!log.contains("refresh-1"), "{log}");
    }

    #[test]
    fn hs2_tvwkms_a_resolved_value_never_prints() {
        let resolved = Resolved {
            value: "secret-value".into(),
            expires_at: 1,
        };
        let printed = format!("{resolved:?}");
        assert!(!printed.contains("secret-value"), "{printed}");
    }
}
