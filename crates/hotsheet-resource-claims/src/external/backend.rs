//! The backend an external plugin serves.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use hotsheet_ticketing::claim_backends::BackendConfiguration;
use hotsheet_ticketing::secrets::SecretStore;

use super::approval::{self, plugin_root};
use super::command::{CommandRunner, native_runner};
use super::exchange::{
    Context, Exchange, NoAnswer, OneShot, Operation, WireClaim, WireError, WireListed, clean,
};
use super::manifest::{ManifestWait, PluginManifest, SettingType, valid_plugin_id};
use super::package::{self, PackageGate};
use super::route::{ClaimBackendRoute, Routed, lifetime_host, route_for};
use super::supervised::Supervised;
use crate::backend::ClaimBackend;
use crate::cancel::WaitCancel;
use crate::codec::{KeyProvider, MetadataCodecs};
use crate::compensate::Withdrawal;
use crate::config::{CredentialKeyProvider, OfflinePolicy};
use crate::error::ClaimError;
use crate::local::LocalBackend;
use crate::model::{
    AcquireRequest, Capabilities, Claim, Grant, Guarantee, Namespace, ResourceRef, WaitOutcome,
    lease_ms, rfc3339, validate_metadata, wait_ms,
};
use crate::token::{self, parse_renewal_token, sha256_hex};

const MAX_CLAIM_ID_LEN: usize = 64;

/// The OS credential-store account of one secret setting of one configuration.
pub fn secret_account(configuration: &str, key: &str) -> String {
    format!("resource-claims.{configuration}.{key}")
}

/// Load the plugin a configuration names, without approving or running it.
pub fn load_plugin(
    home: &Path,
    configuration: &BackendConfiguration,
) -> Result<PluginManifest, ClaimError> {
    let id = configuration.setting("plugin").ok_or_else(|| {
        ClaimError::Invalid(format!(
            "configuration '{}' needs --setting plugin=<id>",
            configuration.id
        ))
    })?;
    if !valid_plugin_id(id) {
        return Err(ClaimError::Invalid(format!(
            "plugin id '{id}' is not valid"
        )));
    }
    let dir = plugin_root(home).join(id);
    if !dir.is_dir() {
        return Err(ClaimError::Unsupported(format!(
            "no claim-backend plugin '{id}': expected a directory {} with a manifest.toml",
            dir.display()
        )));
    }
    PluginManifest::load(&dir).map_err(|error| ClaimError::Unsupported(error.to_string()))
}

/// Check a configuration's settings against its plugin's manifest: no unknown keys, no
/// secret-typed key in a file that may be checked in, choices honoured, and every
/// required plain setting present. Secret settings are checked where they are used.
pub fn check_settings(
    manifest: &PluginManifest,
    configuration: &BackendConfiguration,
) -> Result<(), ClaimError> {
    for (key, value) in &configuration.settings {
        if key == "plugin" || key == package::PACKAGE_SETTING {
            continue;
        }
        let Some(spec) = manifest.setting(key) else {
            let known: Vec<&str> = manifest.settings.iter().map(|s| s.key.as_str()).collect();
            return Err(ClaimError::Invalid(format!(
                "plugin '{}' has no setting '{key}'; it takes {}",
                manifest.id,
                if known.is_empty() {
                    "none".to_owned()
                } else {
                    known.join(", ")
                }
            )));
        };
        match spec.kind {
            SettingType::Secret => {
                return Err(ClaimError::Invalid(format!(
                    "setting '{key}' is a secret: never put it in a configuration; run `hotsheet-cli resource backend secret {} {key}` and give the value on standard input",
                    configuration.id
                )));
            }
            SettingType::Choice if !spec.choices.contains(value) => {
                return Err(ClaimError::Invalid(format!(
                    "setting '{key}' must be one of {}",
                    spec.choices.join(", ")
                )));
            }
            _ => {}
        }
    }
    for spec in &manifest.settings {
        if spec.required
            && spec.kind != SettingType::Secret
            && spec.default.is_none()
            && !configuration.settings.contains_key(&spec.key)
        {
            return Err(ClaimError::Invalid(format!(
                "plugin '{}' needs setting '{}' ({}); add --setting {}=<value>",
                manifest.id, spec.key, spec.label, spec.key
            )));
        }
    }
    Ok(())
}

/// The settings object a plugin receives on stdin: plain settings from the
/// configuration, secrets from the credential store, defaults filled in.
pub fn resolve_settings<S: SecretStore + ?Sized>(
    manifest: &PluginManifest,
    configuration: &BackendConfiguration,
    secrets: &S,
) -> Result<Value, ClaimError> {
    check_settings(manifest, configuration)?;
    let mut resolved = Map::new();
    for spec in &manifest.settings {
        let value = match spec.kind {
            SettingType::Secret => secrets
                .get(&secret_account(&configuration.id, &spec.key))
                .map_err(|e| ClaimError::BackendUnreachable(format!("OS credential store: {e}")))?,
            _ => configuration
                .settings
                .get(&spec.key)
                .cloned()
                .or_else(|| spec.default.clone()),
        };
        match value {
            Some(value) => {
                resolved.insert(spec.key.clone(), Value::String(value));
            }
            None if spec.required => {
                return Err(ClaimError::Unsupported(format!(
                    "plugin '{}' needs the secret '{}': run `hotsheet-cli resource backend secret {} {}` and give the value on standard input",
                    manifest.id, spec.key, configuration.id, spec.key
                )));
            }
            None => {}
        }
    }
    Ok(Value::Object(resolved))
}

/// A credential store shared between the settings reader and the key provider.
#[derive(Clone)]
pub struct SharedSecrets(pub Arc<dyn SecretStore + Send + Sync>);

impl SecretStore for SharedSecrets {
    fn set(
        &self,
        account: &str,
        secret: &str,
    ) -> Result<(), hotsheet_ticketing::secrets::SecretError> {
        self.0.set(account, secret)
    }
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<String>, hotsheet_ticketing::secrets::SecretError> {
        self.0.get(account)
    }
    fn delete(&self, account: &str) -> Result<bool, hotsheet_ticketing::secrets::SecretError> {
        self.0.delete(account)
    }
}

/// The backend a configuration of kind `external` selects, reading secrets from the OS
/// credential store. The plugin must be approved as it stands; every operation checks
/// that again.
///
/// HS2-EPAEFN: each operation runs through the packaged `claim-backends` bridge while that
/// package is approved and answering ([`route_for`]: the process's lifetime route for
/// `home`, else the package beside this executable on the backend's own supervisor), and in
/// process otherwise.
pub fn backend_for(
    home: &Path,
    configuration: &BackendConfiguration,
) -> Result<Arc<dyn ClaimBackend>, ClaimError> {
    if package::package_id(configuration).is_some() {
        // HS2-SC7B2V: a package that is the backend itself, on the server's lifetime
        // supervisor when there is one, else on this backend's own.
        return package_backend_with(
            home,
            configuration,
            SharedSecrets(Arc::new(hotsheet_ticketing::OsKeychain::at(home))),
            lifetime_host(home),
        );
    }
    routed_backend_with(
        home,
        configuration,
        SharedSecrets(Arc::new(hotsheet_ticketing::OsKeychain::at(home))),
        route_for(home),
    )
}

/// HS2-EPAEFN: [`backend_with`] whose operations run through `route` while it admits them
/// ([`ClaimBackendRoute::admit`]), and in process otherwise; `None` is [`backend_with`].
pub fn routed_backend_with(
    home: &Path,
    configuration: &BackendConfiguration,
    secrets: SharedSecrets,
    route: Option<ClaimBackendRoute>,
) -> Result<Arc<dyn ClaimBackend>, ClaimError> {
    build(home, configuration, secrets, |manifest, settings| {
        let native = OneShot {
            runner: native_runner(),
            program: manifest.program.clone(),
            args: manifest.args.clone(),
        };
        match route {
            None => Arc::new(native),
            Some(route) => Arc::new(Routed {
                native,
                supervised: supervised(
                    manifest,
                    settings,
                    Arc::clone(route.host()),
                    route.plugin_id(),
                ),
                route,
            }),
        }
    })
}

/// [`backend_for`] over an explicit credential store (tests inject a synthetic one).
pub fn backend_with(
    home: &Path,
    configuration: &BackendConfiguration,
    secrets: SharedSecrets,
) -> Result<Arc<dyn ClaimBackend>, ClaimError> {
    build(home, configuration, secrets, |manifest, _| {
        Arc::new(OneShot {
            runner: native_runner(),
            program: manifest.program.clone(),
            args: manifest.args.clone(),
        })
    })
}

/// HS2-DRMG92: [`backend_with`] whose operations travel through the plugin protocol to
/// `package`, a `claim_backend` plugin registered on `host` (the first-party bridge
/// `hs-claim-backend`), which runs the configuration's approved v1 command. Hot Sheet's
/// own rules apply exactly as on the in-process path; only the transport differs.
pub fn supervised_backend_with(
    home: &Path,
    configuration: &BackendConfiguration,
    secrets: SharedSecrets,
    host: Arc<hotsheet_plugin_host::PluginHost>,
    package: &str,
) -> Result<Arc<dyn ClaimBackend>, ClaimError> {
    build(home, configuration, secrets, |manifest, settings| {
        Arc::new(supervised(manifest, settings, host, package))
    })
}

/// The bridge exchange that runs `manifest`'s approved v1 command, redacting its resolved
/// secret settings from the plugin log.
fn supervised(
    manifest: &PluginManifest,
    settings: &Value,
    host: Arc<hotsheet_plugin_host::PluginHost>,
    package: &str,
) -> Supervised {
    let secrets = manifest
        .settings
        .iter()
        .filter(|spec| spec.kind == SettingType::Secret)
        .filter_map(|spec| settings.get(&spec.key).and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    Supervised {
        host,
        package: package.to_owned(),
        legacy: Some((manifest.program.clone(), manifest.args.clone())),
        secrets,
    }
}

/// HS2-SC7B2V: the backend of a configuration naming an approved third-party
/// `claim_backend` package (`--setting package=<id>`), run on `host` or, without one, on a
/// supervisor the backend owns. The package's `Describe` stands for the v1 manifest; every
/// operation re-checks the package approval and goes through the shared supervisor with
/// no `legacy` command.
pub fn package_backend_with(
    home: &Path,
    configuration: &BackendConfiguration,
    secrets: SharedSecrets,
    host: Option<Arc<hotsheet_plugin_host::PluginHost>>,
) -> Result<Arc<dyn ClaimBackend>, ClaimError> {
    let (gate, manifest) = package::admit(home, configuration, host)?;
    let settings = resolve_settings(&manifest, configuration, &secrets)?;
    let keys: Option<Arc<dyn KeyProvider>> = match configuration.credential {
        Some(_) => Some(Arc::new(CredentialKeyProvider::new(
            secrets,
            configuration,
        )?)),
        None => None,
    };
    let mut exchange = supervised(&manifest, &settings, Arc::clone(&gate.host), &gate.key);
    exchange.legacy = None;
    let mut backend = ExternalBackend::with_exchange(
        home,
        manifest,
        &configuration.id,
        settings,
        keys,
        Arc::new(exchange),
    )
    .with_offline(configuration.offline);
    backend.gate = Gate::Package(Arc::new(gate));
    Ok(Arc::new(backend))
}

/// The manifest a configuration's backend declares: a v1 directory's `manifest.toml`, or
/// a package's `Describe` (HS2-SC7B2V), which runs the approved package once.
pub fn configuration_manifest(
    home: &Path,
    configuration: &BackendConfiguration,
) -> Result<PluginManifest, ClaimError> {
    if package::package_id(configuration).is_some() {
        return package::admit(home, configuration, lifetime_host(home))
            .map(|(_, manifest)| manifest);
    }
    load_plugin(home, configuration)
}

fn build(
    home: &Path,
    configuration: &BackendConfiguration,
    secrets: SharedSecrets,
    exchange: impl FnOnce(&PluginManifest, &Value) -> Arc<dyn Exchange>,
) -> Result<Arc<dyn ClaimBackend>, ClaimError> {
    let manifest = load_plugin(home, configuration)?;
    approval::require(home, &manifest.id, &manifest.dir)?;
    let settings = resolve_settings(&manifest, configuration, &secrets)?;
    let keys: Option<Arc<dyn KeyProvider>> = match configuration.credential {
        Some(_) => Some(Arc::new(CredentialKeyProvider::new(
            secrets,
            configuration,
        )?)),
        None => None,
    };
    let exchange = exchange(&manifest, &settings);
    Ok(Arc::new(
        ExternalBackend::with_exchange(home, manifest, &configuration.id, settings, keys, exchange)
            .with_offline(configuration.offline),
    ))
}

pub struct ExternalBackend {
    home: std::path::PathBuf,
    manifest: PluginManifest,
    configuration: String,
    /// Resolved settings, secrets included. Written to the plugin's stdin and nowhere else.
    settings: Value,
    keys: Option<Arc<dyn KeyProvider>>,
    /// HS2-DRMG92: how an operation reaches the plugin: the v1 one-shot run in this
    /// process, or the plugin protocol through the shared supervisor.
    exchange: Arc<dyn Exchange>,
    /// HS2-NYXQ3Y: the advisory fallback of a `provisional` configuration; `None` fails
    /// closed (the default).
    fallback: Option<LocalBackend>,
    /// HS2-SC7B2V: which approval each operation re-checks first.
    gate: Gate,
}

/// The approval an operation re-checks before it is sent.
enum Gate {
    /// A v1 `claim-backends/<id>/` directory's approval.
    V1,
    /// An installed package's machine approval, pinned to its approved digest.
    Package(Arc<PackageGate>),
}

impl std::fmt::Debug for ExternalBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalBackend")
            .field("plugin", &self.manifest.id)
            .field("configuration", &self.configuration)
            .field("provisional", &self.fallback.is_some())
            .finish_non_exhaustive()
    }
}

impl ExternalBackend {
    pub fn new(
        home: &Path,
        manifest: PluginManifest,
        configuration: &str,
        settings: Value,
        keys: Option<Arc<dyn KeyProvider>>,
        runner: Arc<dyn CommandRunner>,
    ) -> Self {
        let exchange = Arc::new(OneShot {
            runner,
            program: manifest.program.clone(),
            args: manifest.args.clone(),
        });
        Self::with_exchange(home, manifest, configuration, settings, keys, exchange)
    }

    /// HS2-DRMG92: a backend whose operations travel by `exchange`. Everything else (the
    /// approval re-check, tokens, validation, withdrawal, the provisional fallback) is the
    /// same for every exchange.
    fn with_exchange(
        home: &Path,
        manifest: PluginManifest,
        configuration: &str,
        settings: Value,
        keys: Option<Arc<dyn KeyProvider>>,
        exchange: Arc<dyn Exchange>,
    ) -> Self {
        Self {
            home: home.to_path_buf(),
            manifest,
            configuration: configuration.to_owned(),
            settings,
            keys,
            exchange,
            fallback: None,
            gate: Gate::V1,
        }
    }

    /// HS2-NYXQ3Y (`docs/36` §36.7): with [`OfflinePolicy::Provisional`], an operation the
    /// plugin answers `backend_unreachable` is served from a local advisory fallback under
    /// `<HOTSHEET_HOME>/resource-claims/provisional/<configuration>`, and a claim taken
    /// there is promoted to the plugin on the first renew the plugin answers again.
    #[must_use]
    pub fn with_offline(mut self, offline: OfflinePolicy) -> Self {
        self.fallback = (offline == OfflinePolicy::Provisional)
            .then(|| LocalBackend::provisional(&self.home, &self.configuration));
        self
    }

    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// Run one operation. The plugin's approval is re-checked first, so edited code never
    /// runs.
    fn call(&self, op: &str, request: Value, timeout: Duration) -> Result<Value, ClaimError> {
        self.call_with(op, None, request, timeout, None)
    }

    /// [`Self::call`] about `target`, so a `held_by` holder attaches to it.
    fn call_for(
        &self,
        target: &ResourceRef,
        op: &str,
        request: Value,
        timeout: Duration,
    ) -> Result<Value, ClaimError> {
        self.call_with(op, Some(target), request, timeout, None)
    }

    fn call_with(
        &self,
        op: &str,
        target: Option<&ResourceRef>,
        request: Value,
        timeout: Duration,
        cancel: Option<&WaitCancel>,
    ) -> Result<Value, ClaimError> {
        self.call_answered(op, target, request, timeout, cancel)?
    }

    /// One plugin invocation. The outer error means no answer was read (refused before
    /// running, a run that failed or timed out, no result line, `ok` with a failing exit),
    /// so the plugin may or may not have acted; the inner error is the plugin's own answered
    /// failure (HS2-Q9HWQC tells them apart to withdraw an unconfirmed grant).
    fn call_answered(
        &self,
        op: &str,
        target: Option<&ResourceRef>,
        request: Value,
        timeout: Duration,
        cancel: Option<&WaitCancel>,
    ) -> Result<Result<Value, ClaimError>, ClaimError> {
        // Refused before running: the plugin did nothing, as an answered failure.
        let approved = match &self.gate {
            Gate::V1 => approval::require(&self.home, &self.manifest.id, &self.manifest.dir),
            Gate::Package(gate) => gate.check(),
        };
        if let Err(error) = approved {
            return Ok(Err(error));
        }
        let context = Context {
            backend: &self.manifest.id,
            configuration: &self.configuration,
            settings: &self.settings,
        };
        let operation = Operation {
            op,
            request,
            timeout,
            cancel,
        };
        let reply =
            self.exchange
                .exchange(&context, operation)
                .map_err(|missing| match missing {
                    NoAnswer::Interrupted => ClaimError::Interrupted,
                    NoAnswer::Unreachable(message) => ClaimError::BackendUnreachable(message),
                })?;
        if reply.ok {
            return Ok(Ok(reply.result));
        }
        let error = reply.error.unwrap_or(WireError {
            code: "unknown".into(),
            message: "the plugin reported a failure".into(),
            holder: None,
        });
        Ok(Err(self.map_error(target, error)))
    }

    fn map_error(&self, target: Option<&ResourceRef>, error: WireError) -> ClaimError {
        let message = clean(&error.message);
        let described = |what: &str| {
            if message.is_empty() {
                what.to_owned()
            } else {
                format!("{what}: {message}")
            }
        };
        match error.code.as_str() {
            "held_by" => match error.holder {
                Some(holder) => match self.claim_from(target, holder) {
                    Ok(holder) => ClaimError::HeldBy {
                        holder: Box::new(holder),
                    },
                    Err(error) => error,
                },
                None => ClaimError::Invalid(format!(
                    "plugin '{}' reported held_by without a holder",
                    self.manifest.id
                )),
            },
            "expired" => ClaimError::Expired,
            "not_holder" => ClaimError::NotHolder,
            "token_invalid" => ClaimError::TokenInvalid,
            "backend_unreachable" => ClaimError::BackendUnreachable(described("plugin backend")),
            "unsupported" => ClaimError::Unsupported(described("plugin")),
            "invalid" => ClaimError::Invalid(described("plugin")),
            "capacity" => ClaimError::Capacity(described("plugin")),
            other => ClaimError::Storage(std::io::Error::other(format!(
                "plugin '{}' error '{}': {message}",
                self.manifest.id,
                clean(other)
            ))),
        }
    }

    /// Validate a claim a plugin reported. A holder whose target is not known here (a
    /// `held_by` error) is read against the request's own target by the caller.
    fn claim_from(
        &self,
        target: Option<&ResourceRef>,
        wire: WireClaim,
    ) -> Result<Claim, ClaimError> {
        let bad = |what: &str| {
            ClaimError::Invalid(format!(
                "plugin '{}' returned an invalid claim: {what}",
                self.manifest.id
            ))
        };
        if wire.claim_id.is_empty()
            || wire.claim_id.len() > MAX_CLAIM_ID_LEN
            || wire.claim_id.chars().any(char::is_control)
        {
            return Err(bad("claim_id"));
        }
        if self.manifest.guarantee == Guarantee::ExclusiveWithFencing && wire.fencing_token == 0 {
            return Err(bad(
                "an exclusive backend must return a fencing_token above 0",
            ));
        }
        if wire.expires_at_ms < wire.acquired_at_ms {
            return Err(bad("expires_at_ms before acquired_at_ms"));
        }
        validate_metadata(&wire.metadata).map_err(|_| bad("metadata"))?;
        let target = target.ok_or_else(|| bad("no target"))?;
        Ok(Claim {
            namespace: target.namespace().clone(),
            resource: target.resource().to_owned(),
            claim_id: wire.claim_id,
            fencing_token: wire.fencing_token,
            guarantee: self.manifest.guarantee,
            acquired_at_ms: wire.acquired_at_ms,
            expires_at_ms: wire.expires_at_ms,
            expires_at: rfc3339(wire.expires_at_ms),
            metadata: wire.metadata,
        })
    }

    fn claim_result(&self, target: &ResourceRef, result: &Value) -> Result<Claim, ClaimError> {
        let claim = result.get("claim").cloned().unwrap_or(Value::Null);
        let wire: WireClaim = serde_json::from_value(claim).map_err(|_| {
            ClaimError::Invalid(format!("plugin '{}' returned no claim", self.manifest.id))
        })?;
        self.claim_from(Some(target), wire)
    }

    /// [`ClaimBackend::wait_free`], ended early by `cancel` (HS2-P234BH). The protocol
    /// already ends a plugin process by stopping it (an operation that outlives its timeout
    /// is killed), so a cancel stops the `wait` process the same way and its answer is
    /// never read: no protocol change, and a plugin must already tolerate being stopped.
    fn wait_until(
        &self,
        target: &ResourceRef,
        timeout: Duration,
        cancel: Option<&WaitCancel>,
    ) -> Result<WaitOutcome, ClaimError> {
        if cancel.is_some_and(WaitCancel::is_cancelled) {
            return Err(ClaimError::Interrupted);
        }
        let timeout_ms = wait_ms(timeout)?;
        if self.manifest.wait == ManifestWait::None || timeout.is_zero() {
            return match self.get(target)? {
                None => Ok(WaitOutcome::Free),
                Some(holder) if timeout.is_zero() => Ok(WaitOutcome::TimedOut {
                    holder: Box::new(holder),
                }),
                Some(_) => Err(ClaimError::Unsupported(format!(
                    "plugin '{}' cannot wait; check again later",
                    self.manifest.id
                ))),
            };
        }
        // One blocking invocation: the plugin parks on its own push signal. The process
        // may run as long as the wait plus its ordinary operation allowance.
        let result = self.call_with(
            "wait",
            Some(target),
            json!({ "target": target.to_string(), "timeout_ms": timeout_ms }),
            timeout + self.timeout(),
            cancel,
        )?;
        if result.get("free").and_then(Value::as_bool) == Some(true) {
            return Ok(WaitOutcome::Free);
        }
        let holder: WireClaim = serde_json::from_value(
            result.get("holder").cloned().unwrap_or(Value::Null),
        )
        .map_err(|_| {
            ClaimError::Invalid(format!(
                "plugin '{}' ended a wait without saying free or naming the holder",
                self.manifest.id
            ))
        })?;
        Ok(WaitOutcome::TimedOut {
            holder: Box::new(self.claim_from(Some(target), holder)?),
        })
    }

    fn timeout(&self) -> Duration {
        self.manifest.timeout
    }

    fn advisory(mut claim: Claim) -> Claim {
        claim.guarantee = Guarantee::AdvisoryOnly;
        claim
    }

    /// The fallback's answer, with every claim in it advisory: a provisional grant and a
    /// provisional holder are never reported as exclusive.
    fn advisory_result<T>(
        result: Result<T, ClaimError>,
        map: impl FnOnce(T) -> T,
    ) -> Result<T, ClaimError> {
        result.map(map).map_err(|error| match error {
            ClaimError::HeldBy { holder } => ClaimError::HeldBy {
                holder: Box::new(Self::advisory(*holder)),
            },
            error => error,
        })
    }

    /// The fallback's answer for a token it may not know. A token it does not know is a
    /// claim the plugin granted, so the plugin's own failure stands.
    fn fallback_or(
        result: Result<Claim, ClaimError>,
        plugin_error: ClaimError,
    ) -> Result<Claim, ClaimError> {
        match result {
            Ok(claim) => Ok(Self::advisory(claim)),
            Err(ClaimError::TokenInvalid) => Err(plugin_error),
            Err(error) => Err(error),
        }
    }

    /// Accept a grant the plugin reported for `claim_id`, or release it (HS2-Q9HWQC): a
    /// grant Hot Sheet refuses must never hold the resource.
    fn accept_grant(
        &self,
        target: &ResourceRef,
        claim_id: &str,
        renewal_token: &str,
        result: &Value,
    ) -> Result<Claim, ClaimError> {
        let reported = result
            .get("claim")
            .and_then(|claim| claim.get("claim_id"))
            .and_then(Value::as_str)
            .filter(|id| *id != claim_id && !id.is_empty() && id.len() <= MAX_CLAIM_ID_LEN)
            .map(str::to_owned);
        let ids: Vec<&str> = std::iter::once(claim_id)
            .chain(reported.as_deref())
            .collect();
        let claim = match self.claim_result(target, result) {
            Ok(claim) => claim,
            Err(error) => return Err(self.withdraw(target, &ids, renewal_token).report(error)),
        };
        if claim.claim_id != claim_id {
            let error = ClaimError::Invalid(format!(
                "plugin '{}' granted a claim other than the one requested",
                self.manifest.id
            ));
            return Err(self.withdraw(target, &ids, renewal_token).report(error));
        }
        Ok(claim)
    }

    /// HS2-NYXQ3Y: the plugin answers again and does not hold this token's claim. When the
    /// fallback holds it, the fallback first verifies the token and its liveness and
    /// durably drops the advisory grant, so a lost answer can never bring it back; then
    /// the plugin is asked to grant the same claim id with the same token digest. Another
    /// holder answers `held_by`, which the ticket-claim layer records as a conflict
    /// (HS2-1SXBK9). An unconfirmed promotion is reported for a renew retry: the caller
    /// still holds the token, so a grant that did land is not orphaned.
    fn promote(
        &self,
        fallback: &LocalBackend,
        target: &ResourceRef,
        renewal_token: &str,
        lease: u64,
        plugin_error: ClaimError,
    ) -> Result<Claim, ClaimError> {
        let local = match fallback.release(renewal_token) {
            Ok(claim) => claim,
            Err(ClaimError::TokenInvalid) => return Err(plugin_error),
            Err(error) => return Err(error),
        };
        let answered = self.call_answered(
            "acquire",
            Some(target),
            json!({
                "target": target.to_string(),
                "claim_id": local.claim_id,
                "token_digest": sha256_hex(renewal_token),
                "duration_ms": lease,
                "metadata": local.metadata,
            }),
            self.timeout(),
            None,
        );
        match answered {
            Ok(Ok(result)) => self.accept_grant(target, &local.claim_id, renewal_token, &result),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(ClaimError::BackendUnreachable(format!(
                "plugin '{}' did not confirm the promotion of the provisional claim; renew again to check it, or acquire a new claim if the plugin holds none",
                self.manifest.id
            ))),
        }
    }

    /// HS2-Q9HWQC: release each claim id this acquire may have been granted, with the
    /// digest of the token it minted, and say what was found. A plugin stores that digest
    /// with the grant, so the release can only end this acquire's own claim.
    fn withdraw(
        &self,
        target: &ResourceRef,
        claim_ids: &[&str],
        renewal_token: &str,
    ) -> Withdrawal {
        let digest = sha256_hex(renewal_token);
        let mut found = Withdrawal::NoneHeld;
        for claim_id in claim_ids {
            let answered = self.call_answered(
                "release",
                Some(target),
                json!({
                    "target": target.to_string(),
                    "claim_id": claim_id,
                    "token_digest": digest,
                }),
                self.timeout(),
                None,
            );
            // Whatever the released claim looks like, an `ok` ended it.
            let outcome = match answered {
                Ok(Ok(_)) => Withdrawal::Released,
                Ok(Err(error)) => Withdrawal::of::<()>(&Err(error)),
                Err(_) => Withdrawal::Unknown,
            };
            found = match (found, outcome) {
                (Withdrawal::Unknown, _) | (_, Withdrawal::Unknown) => Withdrawal::Unknown,
                (Withdrawal::Released, _) | (_, Withdrawal::Released) => Withdrawal::Released,
                _ => Withdrawal::NoneHeld,
            };
        }
        found
    }
}

impl ClaimBackend for ExternalBackend {
    fn capabilities(&self) -> Capabilities {
        self.manifest.capabilities()
    }

    fn codecs(&self) -> Result<MetadataCodecs, ClaimError> {
        let keys = self.keys.as_ref().ok_or_else(|| {
            ClaimError::Unsupported(format!(
                "configuration '{}' has no credential, so only plain: metadata is accepted",
                self.configuration
            ))
        })?;
        Ok(MetadataCodecs::new(&keys.key()?)?)
    }

    fn acquire(&self, target: &ResourceRef, request: &AcquireRequest) -> Result<Grant, ClaimError> {
        validate_metadata(&request.metadata)?;
        if request.metadata.len() > self.manifest.max_metadata_entries {
            return Err(ClaimError::Invalid(format!(
                "plugin '{}' accepts at most {} metadata entries",
                self.manifest.id, self.manifest.max_metadata_entries
            )));
        }
        let lease = lease_ms(request.duration)?;
        if request.duration > self.manifest.max_lease {
            return Err(ClaimError::Invalid(format!(
                "plugin '{}' allows a lease of at most {} s",
                self.manifest.id,
                self.manifest.max_lease.as_secs()
            )));
        }
        let claim_id = ulid::Ulid::new().to_string();
        let renewal_token = token::mint(target, &claim_id)?;
        let answered = self.call_answered(
            "acquire",
            Some(target),
            json!({
                "target": target.to_string(),
                "claim_id": claim_id,
                "token_digest": sha256_hex(&renewal_token),
                "duration_ms": lease,
                "metadata": request.metadata,
            }),
            self.timeout(),
            None,
        );
        let result = match answered {
            Ok(Ok(result)) => result,
            // HS2-NYXQ3Y: the plugin answered that its store cannot be reached, so it took
            // nothing and a provisional configuration grants an advisory claim locally. A
            // run with no answer below may have granted, so it never falls back.
            Ok(Err(ClaimError::BackendUnreachable(_))) if self.fallback.is_some() => {
                let fallback = self.fallback.as_ref().expect("checked above");
                return Self::advisory_result(fallback.acquire(target, request), |mut grant| {
                    grant.claim = Self::advisory(grant.claim);
                    grant
                });
            }
            // The plugin answered a failure (`held_by`, `capacity`, ...): it took nothing.
            Ok(Err(error)) => return Err(error),
            // HS2-Q9HWQC: no answer was read, so the plugin may have granted. Release the
            // claim this acquire asked for before reporting.
            Err(error) => {
                return Err(self
                    .withdraw(target, &[&claim_id], &renewal_token)
                    .report(error));
            }
        };
        // HS2-Q9HWQC: the plugin granted, but a grant Hot Sheet refuses is released, so a
        // claim nobody receives a token for never holds the resource.
        let claim = self.accept_grant(target, &claim_id, &renewal_token, &result)?;
        Ok(Grant {
            claim,
            renewal_token: renewal_token.into(),
        })
    }

    fn acquire_wait(
        &self,
        target: &ResourceRef,
        request: &AcquireRequest,
        timeout: Duration,
    ) -> Result<Grant, ClaimError> {
        wait_ms(timeout)?;
        let deadline = Instant::now() + timeout;
        loop {
            match self.acquire(target, request) {
                Err(ClaimError::HeldBy { holder }) => {
                    // HS2-4P3RH8: a slow initial acquire can consume the whole wait budget.
                    if self.manifest.wait == ManifestWait::None && !timeout.is_zero() {
                        return Err(ClaimError::Unsupported(format!(
                            "plugin '{}' cannot wait; acquire again later",
                            self.manifest.id
                        )));
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(ClaimError::WaitTimedOut { holder });
                    }
                    if let WaitOutcome::TimedOut { holder } = self.wait_free(target, remaining)? {
                        return Err(ClaimError::WaitTimedOut { holder });
                    }
                }
                other => return other,
            }
        }
    }

    fn renew(&self, renewal_token: &str, duration: Duration) -> Result<Claim, ClaimError> {
        let lease = lease_ms(duration)?;
        let parsed = parse_renewal_token(renewal_token)?;
        let answered = self.call_answered(
            "renew",
            Some(&parsed.target),
            json!({
                "target": parsed.target.to_string(),
                "claim_id": parsed.claim_id,
                "token_digest": sha256_hex(renewal_token),
                "duration_ms": lease,
            }),
            self.timeout(),
            None,
        );
        let Some(fallback) = &self.fallback else {
            return self.claim_result(&parsed.target, &answered??);
        };
        match answered {
            Ok(Ok(result)) => self.claim_result(&parsed.target, &result),
            // HS2-NYXQ3Y: reachable, and the plugin does not hold this claim: promote the
            // fallback's advisory claim, if it holds one.
            Ok(Err(error @ (ClaimError::TokenInvalid | ClaimError::NotHolder))) => {
                self.promote(fallback, &parsed.target, renewal_token, lease, error)
            }
            // Unreachable (answered, or a renew run with no answer, which only extends a
            // lease): an advisory claim renews locally.
            Ok(Err(error @ ClaimError::BackendUnreachable(_)))
            | Err(error @ ClaimError::BackendUnreachable(_)) => {
                Self::fallback_or(fallback.renew(renewal_token, duration), error)
            }
            Ok(Err(error)) | Err(error) => Err(error),
        }
    }

    fn release(&self, renewal_token: &str) -> Result<Claim, ClaimError> {
        let parsed = parse_renewal_token(renewal_token)?;
        let answered = self.call_answered(
            "release",
            Some(&parsed.target),
            json!({
                "target": parsed.target.to_string(),
                "claim_id": parsed.claim_id,
                "token_digest": sha256_hex(renewal_token),
            }),
            self.timeout(),
            None,
        );
        let Some(fallback) = &self.fallback else {
            return self.claim_result(&parsed.target, &answered??);
        };
        match answered {
            Ok(Ok(result)) => self.claim_result(&parsed.target, &result),
            // HS2-NYXQ3Y: the plugin does not hold this claim, or cannot be reached: an
            // advisory claim the fallback holds is released there.
            Ok(Err(
                error @ (ClaimError::TokenInvalid
                | ClaimError::NotHolder
                | ClaimError::BackendUnreachable(_)),
            ))
            | Err(error @ ClaimError::BackendUnreachable(_)) => {
                Self::fallback_or(fallback.release(renewal_token), error)
            }
            Ok(Err(error)) | Err(error) => Err(error),
        }
    }

    fn get(&self, target: &ResourceRef) -> Result<Option<Claim>, ClaimError> {
        let answered = self.call_answered(
            "get",
            Some(target),
            json!({ "target": target.to_string() }),
            self.timeout(),
            None,
        );
        let result = match (answered, &self.fallback) {
            (Ok(Ok(result)), _) => result,
            // HS2-NYXQ3Y: while the plugin cannot be reached, a provisional configuration
            // reads its advisory fallback.
            (
                Ok(Err(ClaimError::BackendUnreachable(_))) | Err(ClaimError::BackendUnreachable(_)),
                Some(fallback),
            ) => return Ok(fallback.get(target)?.map(Self::advisory)),
            (Ok(Err(error)) | Err(error), _) => return Err(error),
        };
        match result.get("claim") {
            None | Some(Value::Null) => Ok(None),
            Some(_) => self.claim_result(target, &result).map(Some),
        }
    }

    fn list(&self, namespace: &Namespace) -> Result<Vec<Claim>, ClaimError> {
        let result = self.call(
            "list",
            json!({ "namespace": namespace.as_str() }),
            self.timeout(),
        )?;
        let listed: Vec<WireListed> = serde_json::from_value(
            result.get("claims").cloned().unwrap_or(Value::Null),
        )
        .map_err(|_| {
            ClaimError::Invalid(format!(
                "plugin '{}' returned no claim list",
                self.manifest.id
            ))
        })?;
        let mut claims = Vec::new();
        for entry in listed {
            let target = ResourceRef::new(namespace.clone(), &entry.resource)?;
            claims.push(self.claim_from(Some(&target), entry.claim)?);
        }
        claims.sort_by(|a, b| a.resource.cmp(&b.resource));
        Ok(claims)
    }

    fn namespaces(&self) -> Result<Vec<Namespace>, ClaimError> {
        let result = self.call("namespaces", json!({}), self.timeout())?;
        let names: Vec<String> =
            serde_json::from_value(result.get("namespaces").cloned().unwrap_or(Value::Null))
                .map_err(|_| {
                    ClaimError::Invalid(format!(
                        "plugin '{}' returned no namespace list",
                        self.manifest.id
                    ))
                })?;
        let mut parsed = names
            .iter()
            .map(|name| Namespace::parse(name))
            .collect::<Result<Vec<_>, _>>()?;
        parsed.sort();
        parsed.dedup();
        Ok(parsed)
    }

    fn wait_free(
        &self,
        target: &ResourceRef,
        timeout: Duration,
    ) -> Result<WaitOutcome, ClaimError> {
        self.wait_until(target, timeout, None)
    }

    fn wait_free_cancellable(
        &self,
        target: &ResourceRef,
        timeout: Duration,
        cancel: &WaitCancel,
    ) -> Result<WaitOutcome, ClaimError> {
        self.wait_until(target, timeout, Some(cancel))
    }

    fn verify_fencing(&self, target: &ResourceRef, fencing_token: u64) -> Result<(), ClaimError> {
        // HS2-NPBDJV (docs/36 §36.2): 0 is never issued, whatever a plugin would answer.
        if fencing_token == 0 {
            return Err(ClaimError::invalid("fencing token was never issued"));
        }
        self.call_for(
            target,
            "verify_fencing",
            json!({ "target": target.to_string(), "fencing_token": fencing_token }),
            self.timeout(),
        )
        .map(|_| ())
    }
}
