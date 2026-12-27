//! HS2-SC7B2V: third-party `claim_backend` packages that are the backend themselves.
//!
//! An `external` configuration selects one with `--setting package=<id>` (never inferred
//! from a v1 directory of the same id: switching one configuration between two
//! implementations would split claim state). The package is a code-bearing plugin in
//! `${HOTSHEET_HOME}/plugins/<id>/` (docs/38 §38.3) that declares `claim_backend`, and it
//! runs only while its bytes match the machine approval that `plugin install`,
//! `plugin trust` or `POST /plugins/{id}/trust` recorded after showing the docs/38 §38.7
//! disclosure. Adding a configuration never approves a package.
//!
//! This mirrors the installed ticket sources (`InstalledTicketSources`, HS2-WTHN4K) and the
//! installed notifiers (HS2-V9TA0W): the package must sit at its canonical path with real
//! files only and a resolvable program, and it is registered pinned to the approved digest
//! under its own key ([`hotsheet_plugin_host::installed_package_key`]), apart from the
//! packaged `claim-backends` bridge and any management registration of the same id.
//!
//! What the v1 manifest declared (guarantee, wait mechanism, metadata and lease bounds,
//! typed settings) comes from `claim_backend.Describe`; Hot Sheet's own bounds cap the
//! plugin's. Every operation then runs through [`super::ExternalBackend`] over the shared
//! supervisor with no `legacy` command, so every host rule is the one v1 backends get, and
//! the approval is re-checked before each operation.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hotsheet_plugin_host::manifest::{PACKAGED_CLAIM_BACKEND_ID, is_valid_plugin_id};
use hotsheet_plugin_host::{CodePluginManifest, HostConfig, PluginHost, TrustStore, code_plugin};
use hotsheet_plugin_protocol::claim_backend::{CAPABILITY, method};
use hotsheet_plugin_protocol::v1;
use hotsheet_ticketing::claim_backends::{BackendConfiguration, valid_setting_key};

use super::manifest::{ManifestWait, PluginManifest, RESERVED_IDS, SettingSpec, SettingType};
use crate::error::ClaimError;
use crate::model::{Guarantee, MAX_LEASE, MAX_METADATA_BYTES, MAX_METADATA_ENTRIES};

/// The configuration setting that names a package.
pub const PACKAGE_SETTING: &str = "package";

/// How long a package operation may take before it counts as unanswered, as a v1
/// manifest's default `timeout_seconds`.
const OPERATION_TIMEOUT: Duration = Duration::from_secs(30);

/// The approved package a configuration runs, registered on its supervisor.
pub(crate) struct PackageGate {
    pub(crate) host: Arc<PluginHost>,
    /// The pinned registration key on [`Self::host`].
    pub(crate) key: String,
    pub(crate) id: String,
    /// Set when the backend owns its supervisor (a CLI or MCP command's).
    _owner: Option<Arc<OwnedHost>>,
}

struct OwnedHost(Arc<PluginHost>);

impl Drop for OwnedHost {
    fn drop(&mut self) {
        self.0.shutdown_all();
    }
}

impl PackageGate {
    /// Refused unless the package still matches its approval; a running process of a
    /// package changed or revoked since is stopped, never sent the operation.
    pub(crate) fn check(&self) -> Result<(), ClaimError> {
        self.host.check_trust(&self.key).map_err(|error| {
            self.host.stop(&self.key);
            ClaimError::Unsupported(format!("claim-backend package '{}': {error}", self.id))
        })
    }
}

fn refuse(id: &str, why: impl std::fmt::Display) -> ClaimError {
    ClaimError::Unsupported(format!("claim-backend package '{id}': {why}"))
}

/// The package id `configuration` names, when it names one.
pub fn package_id(configuration: &BackendConfiguration) -> Option<&str> {
    configuration.setting(PACKAGE_SETTING)
}

/// The installed package `id`: its canonical directory and code-bearing manifest. Grants
/// nothing and runs nothing.
pub fn installed_package(
    home: &Path,
    id: &str,
) -> Result<(PathBuf, CodePluginManifest), ClaimError> {
    if !is_valid_plugin_id(id) || RESERVED_IDS.contains(&id) || id == PACKAGED_CLAIM_BACKEND_ID {
        return Err(ClaimError::Invalid(format!(
            "'{id}' cannot name a claim-backend package"
        )));
    }
    let root = hotsheet_sync::paths::canonicalize(home)
        .map_err(|_| refuse(id, "the machine plugin directory is unavailable"))?
        .join("plugins");
    let dir = root.join(id);
    if hotsheet_sync::paths::canonicalize(&dir).ok().as_ref() != Some(&dir) {
        return Err(refuse(
            id,
            format!(
                "no package installed at plugins/{id}; install it with `hotsheet-cli plugin install <dir>`"
            ),
        ));
    }
    code_plugin::validate_package_files(&dir).map_err(|error| refuse(id, error))?;
    let manifest = CodePluginManifest::load(&dir).map_err(|error| refuse(id, error))?;
    if !manifest.capabilities.iter().any(|c| c == CAPABILITY) {
        return Err(refuse(id, "the package does not implement claim_backend"));
    }
    manifest
        .resolve_program(&dir)
        .map_err(|error| refuse(id, error))?;
    Ok((dir, manifest))
}

/// Admit the package `configuration` names on `host` (the server's lifetime supervisor),
/// else on a supervisor of its own, and describe it. Refused before anything runs unless
/// the package is installed and matches its machine approval.
pub(crate) fn admit(
    home: &Path,
    configuration: &BackendConfiguration,
    host: Option<Arc<PluginHost>>,
) -> Result<(PackageGate, PluginManifest), ClaimError> {
    let id = package_id(configuration).ok_or_else(|| {
        ClaimError::Invalid(format!(
            "configuration '{}' names no package",
            configuration.id
        ))
    })?;
    if configuration.setting("plugin").is_some() {
        return Err(ClaimError::Invalid(format!(
            "configuration '{}' names both a v1 plugin and a package; keep one",
            configuration.id
        )));
    }
    let (dir, _) = installed_package(home, id)?;
    let approval = TrustStore::new(home)
        .approval(id)
        .map_err(|error| refuse(id, error))?
        .ok_or_else(|| {
            refuse(
                id,
                format!(
                    "the package is not approved on this machine; review it, then run `hotsheet-cli plugin trust {id}`"
                ),
            )
        })?;
    let (host, owner) = match host {
        Some(host) => (host, None),
        None => {
            let host_name = std::env::current_exe()
                .ok()
                .and_then(|path| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "hotsheet".to_owned());
            let host = PluginHost::new(HostConfig::new(
                home.to_path_buf(),
                &host_name,
                env!("CARGO_PKG_VERSION"),
            ));
            (Arc::clone(&host), Some(Arc::new(OwnedHost(host))))
        }
    };
    // A revision whose approval moved on keeps no process on a shared supervisor.
    for digest in host.installed_package_digests(CAPABILITY, id) {
        if digest != approval.digest {
            host.retire(&hotsheet_plugin_host::installed_package_key(
                CAPABILITY, id, &digest,
            ));
        }
    }
    let key = host
        .register_installed_package(&dir, &approval.digest, CAPABILITY)
        .map_err(|error| refuse(id, error))?;
    let gate = PackageGate {
        host,
        key,
        id: id.to_owned(),
        _owner: owner,
    };
    gate.check()?;
    let reply: v1::ClaimBackendDescribeReply = gate
        .host
        .call(&gate.key, method::DESCRIBE.name(), &v1::Empty {}, None)
        .map_err(|error| {
            ClaimError::BackendUnreachable(format!(
                "claim-backend package '{id}': {}: {}",
                method::DESCRIBE.name(),
                error.message
            ))
        })?;
    let manifest = described(id, &dir, &reply)?;
    Ok((gate, manifest))
}

fn kind(value: &str) -> Option<SettingType> {
    match value {
        "string" => Some(SettingType::String),
        "secret" => Some(SettingType::Secret),
        "choice" => Some(SettingType::Choice),
        _ => None,
    }
}

/// The manifest a package's `Describe` reply stands for, validated by the v1 manifest's
/// rules. Hot Sheet's own bounds cap the plugin's.
pub(crate) fn described(
    id: &str,
    dir: &Path,
    reply: &v1::ClaimBackendDescribeReply,
) -> Result<PluginManifest, ClaimError> {
    let bad = |why: String| refuse(id, format!("{} {why}", method::DESCRIBE.name()));
    let guarantee = match reply.guarantee.as_str() {
        "exclusive_with_fencing" => Guarantee::ExclusiveWithFencing,
        "advisory_only" => Guarantee::AdvisoryOnly,
        other => return Err(bad(format!("gave an unknown guarantee {other:?}"))),
    };
    let wait = match reply.wait.as_str() {
        "none" => ManifestWait::None,
        "blocking" => ManifestWait::Blocking,
        other => return Err(bad(format!("gave an unknown wait mechanism {other:?}"))),
    };
    let display_name = reply.display_name.trim();
    if display_name.is_empty() || display_name.chars().any(char::is_control) {
        return Err(bad("gave no usable display name".into()));
    }
    let mut settings = Vec::new();
    for field in &reply.settings {
        if !valid_setting_key(&field.key) || field.key == "plugin" || field.key == PACKAGE_SETTING {
            return Err(bad(format!("gave an invalid setting key {:?}", field.key)));
        }
        if settings.iter().any(|s: &SettingSpec| s.key == field.key) {
            return Err(bad(format!("declared setting {:?} twice", field.key)));
        }
        let kind = kind(&field.kind)
            .ok_or_else(|| bad(format!("gave setting {:?} an unknown type", field.key)))?;
        if kind == SettingType::Choice && field.choices.is_empty() {
            return Err(bad(format!(
                "gave choice setting {:?} no choices",
                field.key
            )));
        }
        if kind == SettingType::Secret && field.default.is_some() {
            return Err(bad(format!(
                "gave secret setting {:?} a default",
                field.key
            )));
        }
        settings.push(SettingSpec {
            key: field.key.clone(),
            label: field.label.clone(),
            kind,
            required: field.required,
            choices: field.choices.clone(),
            default: field.default.clone(),
        });
    }
    let bound = |value: Option<u64>, max: usize| {
        value.map_or(max, |n| usize::try_from(n).unwrap_or(usize::MAX).min(max))
    };
    Ok(PluginManifest {
        id: id.to_owned(),
        display_name: display_name.to_owned(),
        description: reply.description.clone(),
        dir: dir.to_path_buf(),
        program: String::new(),
        args: Vec::new(),
        timeout: OPERATION_TIMEOUT,
        guarantee,
        wait,
        max_metadata_entries: bound(reply.max_metadata_entries, MAX_METADATA_ENTRIES),
        max_metadata_bytes: bound(reply.max_metadata_bytes, MAX_METADATA_BYTES),
        max_lease: reply
            .max_lease_seconds
            .map_or(MAX_LEASE, |s| Duration::from_secs(s).min(MAX_LEASE)),
        settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    type Edit = Box<dyn Fn(&mut v1::ClaimBackendDescribeReply)>;

    fn reply() -> v1::ClaimBackendDescribeReply {
        v1::ClaimBackendDescribeReply {
            display_name: "Example".into(),
            description: String::new(),
            guarantee: "exclusive_with_fencing".into(),
            wait: "blocking".into(),
            max_metadata_entries: Some(1_000_000),
            max_metadata_bytes: Some(4),
            max_lease_seconds: Some(u64::MAX),
            settings: vec![v1::ClaimBackendSettingField {
                key: "token".into(),
                label: "Token".into(),
                kind: "secret".into(),
                required: true,
                choices: Vec::new(),
                default: None,
            }],
        }
    }

    /// HS2-SC7B2V: a description becomes a manifest whose bounds Hot Sheet caps.
    #[test]
    fn hs2_sc7b2v_a_description_is_capped_by_host_bounds() {
        let manifest = described("example", Path::new("/p"), &reply()).unwrap();
        assert_eq!(manifest.guarantee, Guarantee::ExclusiveWithFencing);
        assert_eq!(manifest.wait, ManifestWait::Blocking);
        assert_eq!(manifest.max_metadata_entries, MAX_METADATA_ENTRIES);
        assert_eq!(manifest.max_metadata_bytes, 4);
        assert_eq!(manifest.max_lease, MAX_LEASE);
        assert_eq!(manifest.settings[0].kind, SettingType::Secret);
        assert!(manifest.program.is_empty(), "a package runs no v1 command");
    }

    /// HS2-SC7B2V: a malicious or malformed description is refused, naming the package.
    #[test]
    fn hs2_sc7b2v_malformed_descriptions_are_refused() {
        let cases: Vec<(&str, Edit)> = vec![
            ("guarantee", Box::new(|r| r.guarantee = "always".into())),
            ("wait", Box::new(|r| r.wait = "poll".into())),
            ("display name", Box::new(|r| r.display_name = " ".into())),
            ("key", Box::new(|r| r.settings[0].key = "../x".into())),
            ("key", Box::new(|r| r.settings[0].key = "package".into())),
            ("type", Box::new(|r| r.settings[0].kind = "file".into())),
            (
                "default",
                Box::new(|r| r.settings[0].default = Some("leak".into())),
            ),
            (
                "twice",
                Box::new(|r| {
                    let again = r.settings[0].clone();
                    r.settings.push(again);
                }),
            ),
            (
                "choices",
                Box::new(|r| r.settings[0].kind = "choice".into()),
            ),
        ];
        for (what, edit) in cases {
            let mut bad = reply();
            edit(&mut bad);
            let error = described("example", Path::new("/p"), &bad)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("claim-backend package 'example'"),
                "{what}: {error}"
            );
            assert!(error.contains(what), "{what}: {error}");
        }
    }
}
