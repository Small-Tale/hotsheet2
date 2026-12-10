//! Install-bound ticket-source connections and checkout-scoped reads (HS2-WTHN4K).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hotsheet_plugin_host::manifest::{SettingKind, is_valid_plugin_id};
use hotsheet_plugin_host::{
    CodePluginManifest, HostConfig, PluginHost, RuntimeTicketProvider, TrustStore,
};
use hotsheet_plugin_protocol::{ticket_source, v1};
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::credential_resolution::{RegistryRead, resolve_registry_key};
use hotsheet_ticketing::{
    KeyRegistry, ProviderCapabilities, ProviderConfigRegistry, ProviderConnection,
    ProviderDescriptor, ProviderError, SecretStore, generate_connection_id,
};
use serde::{Deserialize, Serialize};

const PROVIDER_PREFIX: &str = "plugin:";

/// The values entered explicitly when attaching a package. Credential values are
/// resolved only for an authorized read, never persisted in a provider record.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledSourceSettings {
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    #[serde(default)]
    pub credential_refs: BTreeMap<String, String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    digest: String,
    values: InstalledSourceSettings,
}

pub fn is_installed_source(provider: &str) -> bool {
    provider.starts_with(PROVIDER_PREFIX)
}

/// The machine and checkout registries that admit a ticket-source process for a read.
pub struct InstalledTicketSources<'a, S> {
    home: &'a Path,
    providers: &'a ProviderConfigRegistry,
    checkouts: &'a CheckoutRegistry,
    keys: &'a KeyRegistry<S>,
    host_name: &'a str,
    host_version: &'a str,
    /// HS2-GGZB37: the server's lifetime supervisor. Without one (the CLI and MCP), each
    /// operation uses its own host, as before.
    shared: Option<Arc<PluginHost>>,
}

impl<'a, S: SecretStore> InstalledTicketSources<'a, S> {
    pub fn new(
        home: &'a Path,
        providers: &'a ProviderConfigRegistry,
        checkouts: &'a CheckoutRegistry,
        keys: &'a KeyRegistry<S>,
        host_name: &'a str,
        host_version: &'a str,
    ) -> Self {
        Self {
            home,
            providers,
            checkouts,
            keys,
            host_name,
            host_version,
            shared: None,
        }
    }

    /// HS2-GGZB37: register on `host`, the serving process's supervisor, so one pinned
    /// process serves every read of an attached package revision. Each revision is its own
    /// registration ([`hotsheet_plugin_host::installed_ticket_source_key`]), apart from packaged
    /// sources and other digests of the same manifest id. A revision no attached connection
    /// pins any more is retired at the next operation.
    #[must_use]
    pub fn with_shared_host(mut self, host: Arc<PluginHost>) -> Self {
        self.shared = Some(host);
        self
    }

    /// Create a stable connection for this approved package and locator and add the
    /// checkout link. An interrupted first attach leaves a disabled record that
    /// the same command can resume. Existing bindings require explicit removal
    /// before changing the package revision or settings.
    pub fn attach(
        &self,
        checkout: &str,
        id: &str,
        locator: &str,
        values: InstalledSourceSettings,
    ) -> Result<ProviderConnection, ProviderError> {
        let project = self
            .checkouts
            .resolve(checkout)
            .map_err(|error| conflict(id, error.to_string()))?;
        if locator.is_empty()
            || locator.trim() != locator
            || locator == ticket_source::VERIFICATION_LOCATOR
        {
            return Err(conflict(id, "a nonempty project locator is required"));
        }
        let (path, manifest) = package(self.home, id)?;
        let trust = TrustStore::new(self.home);
        let digest = trust
            .approval(id)
            .map_err(|error| conflict(id, error.to_string()))?
            .ok_or_else(|| conflict(id, "the installed package has no machine approval"))?
            .digest;
        let (host, key) = self.bound_host(id, &path, &digest)?;
        validate_values(&manifest, &values)?;
        let desired = Binding { digest, values };
        let provider = format!("{PROVIDER_PREFIX}{id}");
        let row = self.providers.update(|records| {
            if let Some(existing) = records.iter().find(|row| row.provider == provider && row.locator == locator) {
                if binding(existing)? != desired {
                    return Err(conflict(&existing.id, "detach the existing connection before changing its package revision or settings"));
                }
                return Ok(existing.clone());
            }
            let row = ProviderConnection {
                id: generate_connection_id(records, &provider, locator),
                provider,
                locator: locator.to_owned(),
                name: Some(manifest.display_name),
                default: false,
                settings: serde_json::to_value(&desired).expect("string-only installed source binding"),
                disabled: true,
            };
            records.push(row.clone());
            records.sort_by(|left, right| left.id.cmp(&right.id));
            Ok(row)
        })?;
        host.check_trust(&key)
            .map_err(|error| conflict(id, error.to_string()))?;
        self.checkouts
            .add_registered_connection(self.providers, &project.id, &row, false)
            .map_err(|error| conflict(&row.id, error.to_string()))?;
        Ok(row)
    }

    /// Perform one read through the current exact checkout link and package approval.
    /// Recheck after a potentially slow key lookup and before returning any results.
    pub fn read<T>(
        &self,
        checkout: &str,
        connection_id: &str,
        read: impl FnOnce(&RuntimeTicketProvider) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        self.retire_detached()?;
        let (project, connection) = self.current(checkout, connection_id)?;
        let id = plugin_id(&connection)?;
        let binding = binding(&connection)?;
        let (path, manifest) = package(self.home, id)?;
        validate_values(&manifest, &binding.values)?;
        let (host, key) = self.bound_host(id, &path, &binding.digest)?;
        let configuration = self.configuration(&connection, binding.values)?;
        self.check_current(&project, &connection)?;
        let open = if self.shared.is_some() {
            // HS2-GGZB37: a changed configuration (a rotated credential or setting)
            // replaces the shared process generation rather than being refused.
            RuntimeTicketProvider::open_shared
        } else {
            RuntimeTicketProvider::open
        };
        let provider = open(
            host.clone(),
            key.clone(),
            Arc::new(configuration),
            descriptor(&connection)?,
        )?;
        self.check_current(&project, &connection)?;
        let result = read(&provider)?;
        self.check_current(&project, &connection)?;
        host.check_trust(&key)
            .map_err(|error| conflict(connection_id, error.to_string()))?;
        Ok(result)
    }

    /// The host and registration key for `id` pinned to `digest`: the shared supervisor
    /// when there is one, otherwise a host of this operation's own.
    fn bound_host(
        &self,
        id: &str,
        path: &Path,
        digest: &str,
    ) -> Result<(Arc<PluginHost>, String), ProviderError> {
        let host = match &self.shared {
            Some(host) => Arc::clone(host),
            None => PluginHost::new(HostConfig::new(
                self.home.to_path_buf(),
                self.host_name,
                self.host_version,
            )),
        };
        let key = match &self.shared {
            Some(_) => host.register_installed_ticket_source(path, digest),
            None => host.register_bound_ticket_source(path, digest),
        }
        .map_err(|error| conflict(id, error))?;
        if let Err(error) = host.check_trust(&key) {
            // HS2-GGZB37: a revoked approval or changed bytes end a shared revision's
            // process at once instead of leaving it idle until the connection detaches.
            if self.shared.is_some() {
                host.retire(&key);
            }
            return Err(conflict(id, error.to_string()));
        }
        Ok((host, key))
    }

    /// HS2-GGZB37: retire the shared host's installed registrations that no connection
    /// record pins any more (its connection was detached or re-attached to another
    /// revision), so their processes end. Without a shared host there is nothing to retire.
    pub fn retire_detached(&self) -> Result<(), ProviderError> {
        let Some(host) = &self.shared else {
            return Ok(());
        };
        let pinned: std::collections::BTreeSet<String> = self
            .providers
            .load()?
            .iter()
            .filter_map(|row| {
                let id = plugin_id(row).ok()?;
                let digest = binding(row).ok()?.digest;
                Some(hotsheet_plugin_host::installed_ticket_source_key(
                    id, &digest,
                ))
            })
            .collect();
        for key in host.installed_ticket_source_keys() {
            if !pinned.contains(&key) {
                host.retire(&key);
            }
        }
        Ok(())
    }

    fn current(
        &self,
        checkout: &str,
        connection_id: &str,
    ) -> Result<(String, ProviderConnection), ProviderError> {
        let (project, source) = self
            .checkouts
            .resolve_source(checkout, connection_id)
            .map_err(|_| ProviderError::UnknownConnection(connection_id.into()))?;
        let connection = self
            .providers
            .load()?
            .into_iter()
            .find(|row| matches_source(&source, row) && row.id == connection_id)
            .ok_or_else(|| ProviderError::UnknownConnection(connection_id.into()))?;
        if connection.disabled {
            return Err(ProviderError::Disabled {
                connection_id: connection.id,
            });
        }
        plugin_id(&connection)?;
        Ok((project.id, connection))
    }

    fn check_current(
        &self,
        checkout: &str,
        expected: &ProviderConnection,
    ) -> Result<(), ProviderError> {
        let (_, current) = self.current(checkout, &expected.id)?;
        if &current != expected {
            return Err(conflict(
                &expected.id,
                "the installed source binding changed during the read",
            ));
        }
        Ok(())
    }

    fn configuration(
        &self,
        row: &ProviderConnection,
        values: InstalledSourceSettings,
    ) -> Result<v1::TicketSourceConfigureRequest, ProviderError> {
        let credentials = values
            .credential_refs
            .into_iter()
            .map(|(field, reference)| {
                // HS2-77WFZ4: a package credential is a static reference, read exactly.
                resolve_registry_key(
                    self.keys,
                    RegistryRead::Exact,
                    &row.provider,
                    &reference,
                    "installed-source",
                )
                .map(|value| (field, value))
                .map_err(|_| ProviderError::Authentication {
                    connection_id: row.id.clone(),
                    message: "a declared credential reference could not be resolved".into(),
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(v1::TicketSourceConfigureRequest {
            connection_id: row.id.clone(),
            locator: row.locator.clone(),
            settings: values
                .settings
                .into_iter()
                .map(|(key, value)| (key, serde_json::Value::String(value).to_string()))
                .collect(),
            credentials,
        })
    }
}

pub(crate) fn descriptor(row: &ProviderConnection) -> Result<ProviderDescriptor, ProviderError> {
    let id = plugin_id(row)?;
    binding(row)?;
    Ok(ProviderDescriptor {
        connection_id: row.id.clone(),
        provider: row.provider.clone(),
        display_name: row.name.as_deref().unwrap_or(id).into(),
        locator: row.locator.clone(),
        default: row.default,
        color: None,
        unverified_recovery: false,
        identity_review_required: false,
        identity_mismatch: false,
        store_unavailable: false,
        ticket_prefix: None,
        capabilities: ProviderCapabilities::default(),
    })
}

fn package(home: &Path, id: &str) -> Result<(PathBuf, CodePluginManifest), ProviderError> {
    if !is_valid_plugin_id(id) {
        return Err(conflict("plugin", "invalid installed package id"));
    }
    let root = hotsheet_sync::paths::canonicalize(home)
        .map_err(|_| conflict(id, "the machine plugin directory is unavailable"))?
        .join("plugins");
    let path = root.join(id);
    if hotsheet_sync::paths::canonicalize(&path).ok().as_ref() != Some(&path) {
        return Err(conflict(
            id,
            "the approved package must be installed in the machine plugin directory",
        ));
    }
    let manifest = CodePluginManifest::load(&path).map_err(|error| conflict(id, error))?;
    if !manifest
        .capabilities
        .iter()
        .any(|item| item == ticket_source::CAPABILITY)
    {
        return Err(conflict(
            id,
            "the installed package does not implement ticket_source",
        ));
    }
    manifest
        .resolve_program(&path)
        .map_err(|error| conflict(id, error))?;
    Ok((path, manifest))
}

fn binding(row: &ProviderConnection) -> Result<Binding, ProviderError> {
    serde_json::from_value(row.settings.clone())
        .map_err(|_| conflict(&row.id, "invalid installed source binding"))
}

fn plugin_id(row: &ProviderConnection) -> Result<&str, ProviderError> {
    row.provider
        .strip_prefix(PROVIDER_PREFIX)
        .filter(|id| is_valid_plugin_id(id))
        .ok_or_else(|| conflict(&row.id, "invalid installed ticket-source identity"))
}

fn matches_source(link: &TicketSource, row: &ProviderConnection) -> bool {
    row.id == link.connection_id && row.provider == link.provider && row.locator == link.locator
}

fn validate_values(
    manifest: &CodePluginManifest,
    values: &InstalledSourceSettings,
) -> Result<(), ProviderError> {
    let refuse = |message| conflict(&manifest.id, message);
    for (key, value) in &values.settings {
        let declared = manifest.settings.iter().find(|setting| &setting.key == key);
        match declared.map(|setting| setting.kind) {
            Some(SettingKind::String) => {}
            Some(SettingKind::Choice)
                if declared.is_some_and(|setting| setting.choices.contains(value)) => {}
            _ => {
                return Err(refuse(
                    "a supplied setting is undeclared or has an invalid value",
                ));
            }
        }
    }
    let scope = format!("plugin.{}.", manifest.id);
    for (key, reference) in &values.credential_refs {
        if !manifest
            .settings
            .iter()
            .any(|setting| &setting.key == key && setting.kind == SettingKind::Secret)
            || !reference.strip_prefix(&scope).is_some_and(|suffix| {
                !suffix.is_empty()
                    && suffix.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
                    })
            })
        {
            return Err(refuse(
                "a credential field is undeclared or the reference is outside this package",
            ));
        }
    }
    for setting in manifest.settings.iter().filter(|setting| setting.required) {
        let supplied = match setting.kind {
            SettingKind::Secret => values.credential_refs.contains_key(&setting.key),
            _ => values.settings.contains_key(&setting.key),
        };
        if !supplied {
            return Err(refuse(
                "a required setting or credential reference is missing",
            ));
        }
    }
    Ok(())
}

fn conflict(id: &str, message: impl Into<String>) -> ProviderError {
    ProviderError::Conflict {
        ticket: id.into(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_ticketing::{FsStore, SecretError, StoreMetadata};

    struct SyntheticKeys;

    impl SecretStore for SyntheticKeys {
        fn get(&self, reference: &str) -> Result<Option<String>, SecretError> {
            assert_eq!(reference, "plugin.synthetic-source.fixture");
            Ok(Some("synthetic-private-value".into()))
        }

        fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
            panic!("read may not write synthetic credentials");
        }

        fn delete(&self, _: &str) -> Result<bool, SecretError> {
            panic!("read may not delete synthetic credentials");
        }
    }

    #[test]
    fn hs2_wthn4k_manifest_admits_only_declared_and_package_scoped_values() {
        let manifest = CodePluginManifest::parse(
            r#"
id = "synthetic-source"
display_name = "Synthetic source"
version = "0.0.0"
protocol = { min = 1, max = 1 }
capabilities = ["ticket_source"]
[executable]
program = "synthetic"
[[settings]]
key = "mode"
label = "Mode"
type = "choice"
choices = ["readonly", "example"]
required = true
[[settings]]
key = "access"
label = "Access"
type = "secret"
required = true
"#,
            "synthetic-source",
        )
        .expect("fixture manifest");
        let valid = InstalledSourceSettings {
            settings: [("mode".into(), "readonly".into())].into(),
            credential_refs: [("access".into(), "plugin.synthetic-source.fixture".into())].into(),
        };
        validate_values(&manifest, &valid).expect("declared choice and package key");
        let mut invalid = valid.clone();
        invalid
            .settings
            .insert("access".into(), "synthetic-private-value".into());
        assert!(validate_values(&manifest, &invalid).is_err());
        invalid = valid.clone();
        invalid.settings.insert("mode".into(), "unknown".into());
        assert!(validate_values(&manifest, &invalid).is_err());
        invalid = valid.clone();
        invalid
            .credential_refs
            .insert("access".into(), "plugin.unrelated.fixture".into());
        assert!(validate_values(&manifest, &invalid).is_err());
        invalid = valid.clone();
        invalid.credential_refs.clear();
        assert!(validate_values(&manifest, &invalid).is_err());

        let home = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(
            home.path().join("synthetic.hs2"),
            &StoreMetadata::new("SYN"),
        )
        .unwrap();
        let providers = ProviderConfigRegistry::for_store_in(home.path(), store.root()).unwrap();
        let checkouts = CheckoutRegistry::new(home.path().join("checkouts.json"));
        let keys = KeyRegistry::new(home.path(), SyntheticKeys);
        let sources = InstalledTicketSources::new(
            home.path(),
            &providers,
            &checkouts,
            &keys,
            "synthetic",
            "0.0.0",
        );
        let row: ProviderConnection = serde_json::from_value(serde_json::json!({
            "id": "synthetic", "provider": "plugin:synthetic-source", "locator": "memory://synthetic",
            "settings": {"digest": "synthetic-digest", "values": valid}
        })).expect("durable binding");
        let saved = serde_json::to_string(&row).unwrap();
        assert!(saved.contains("plugin.synthetic-source.fixture"));
        assert!(!saved.contains("synthetic-private-value"));
        let values = binding(&row).unwrap().values;
        let request = sources.configuration(&row, values).unwrap();
        assert_eq!(request.settings["mode"], "\"readonly\"");
        assert_eq!(request.credentials.len(), 1);
        assert_eq!(request.credentials["access"], "synthetic-private-value");
    }
}
