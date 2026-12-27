//! The claim backend configuration workflow (HS2-JJWESD, HS2-VXGJTD,
//! `docs/36-resource-claims.md` §36.13): list, add or update, remove, test, keys, and
//! namespace and source bindings. `hotsheet-cli resource backend|namespace|source` and
//! the server's `/resource-claim-backends` routes both call these functions, so the
//! headless and graphical paths share one implementation.
//!
//! Nothing here returns key material except [`BackendAdmin::export_key`], which only the
//! CLI's explicit `backend key --export` calls. Views name a credential account, never a
//! secret.

use std::path::Path;

use serde_json::{Value, json};

use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::claim_backends::{
    BackendConfiguration, BackendKind, Change, ClaimRegistry, Registries, RegistryError, Scope,
    validate_id, validate_source,
};
use hotsheet_ticketing::secrets::SecretStore;

use crate::config::{
    OfflinePolicy, TestReport, configuration_json, export_key, generate_key, import_key,
    key_next_step, test_configuration,
};
use crate::error::ClaimError;
use crate::external::{
    ApprovalState, approval_state, approve_if_new, check_settings, configuration_manifest,
    load_plugin, package_id,
};
use crate::model::Namespace;
use crate::upstash::{TOKEN_SETTING, check_settings as check_upstash_settings};

/// A failed configuration request: a stable code (§36.5 plus `not_found`, `in_use`) and
/// a message that never contains a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminError {
    pub code: &'static str,
    pub message: String,
}

impl AdminError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid", message)
    }

    /// The HTTP status a server route answers this error with.
    pub fn http_status(&self) -> u16 {
        match self.code {
            "invalid" => 400,
            "not_found" => 404,
            "in_use" | "plugin_not_approved" => 409,
            "unsupported" => 501,
            "backend_unreachable" => 503,
            _ => 500,
        }
    }
}

impl std::fmt::Display for AdminError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Registry messages already lead with their code (`invalid: ...`); do not repeat it.
        let prefix = format!("{}: ", self.code);
        if self.message.starts_with(&prefix) {
            f.write_str(&self.message)
        } else {
            write!(f, "{prefix}{}", self.message)
        }
    }
}

impl std::error::Error for AdminError {}

impl From<RegistryError> for AdminError {
    fn from(error: RegistryError) -> Self {
        Self::new(error.code(), error.to_string())
    }
}

impl From<ClaimError> for AdminError {
    fn from(error: ClaimError) -> Self {
        Self::new(error.code(), error.to_string())
    }
}

fn secret_error(error: hotsheet_ticketing::secrets::SecretError) -> AdminError {
    AdminError::new(
        "backend_unreachable",
        format!("OS credential store: {error}"),
    )
}

/// Which registry a write goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteScope {
    /// `<HOTSHEET_HOME>/resource-claims/configurations.json`.
    Machine,
    /// `<project>/.hotsheet2/resource-claims.json`, committed when the project is a store.
    Project,
}

impl WriteScope {
    pub fn parse(text: &str) -> Result<Self, AdminError> {
        match text {
            "machine" => Ok(Self::Machine),
            "project" => Ok(Self::Project),
            other => Err(AdminError::invalid(format!(
                "scope is machine or project, not '{other}'"
            ))),
        }
    }
}

/// How a configuration is created or updated (`resource backend add`).
#[derive(Debug, Clone, Default)]
pub struct AddConfiguration {
    pub id: String,
    /// `local`, `git-ref`, `upstash-redis`, or `external` (underscores accepted).
    pub kind: String,
    /// Non-secret settings in the order given; a repeated key is refused.
    pub settings: Vec<(String, String)>,
    /// Keep a metadata key in the OS credential store under `resource-claims.<id>`.
    pub credential: bool,
    /// With `credential`, do not generate the key on create (HS2-EWGPTZ).
    pub no_key: bool,
    pub offline: OfflinePolicy,
}

/// What a source binding names: a configuration, or the one another source uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceTarget {
    Backend(String),
    Like(String),
}

/// Whether adding an `external` configuration may approve its plugin's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginTrust {
    /// The person ran the CLI on this machine: adding approves the plugin as it is now,
    /// once (HS2-208RB1's rule).
    ApproveNew,
    /// A server request: the plugin must already be approved through
    /// `hotsheet-cli resource plugin trust`; a request never trusts new code.
    RequireApproved,
}

/// The configuration workflow over one machine home, an optional project, and the
/// credential store that holds configuration keys.
pub struct BackendAdmin<'a, S> {
    home: &'a Path,
    project: Option<&'a Path>,
    secrets: &'a S,
    trust: PluginTrust,
}

impl<'a, S: SecretStore> BackendAdmin<'a, S> {
    pub fn new(home: &'a Path, project: Option<&'a Path>, secrets: &'a S) -> Self {
        Self {
            home,
            project,
            secrets,
            trust: PluginTrust::ApproveNew,
        }
    }

    #[must_use]
    pub fn with_plugin_trust(mut self, trust: PluginTrust) -> Self {
        self.trust = trust;
        self
    }

    fn scope(&self, scope: WriteScope) -> Result<Scope, AdminError> {
        match scope {
            WriteScope::Machine => Ok(Scope::Machine {
                home: self.home.to_path_buf(),
            }),
            WriteScope::Project => self
                .project
                .map(|root| Scope::Project {
                    root: root.to_path_buf(),
                })
                .ok_or_else(|| AdminError::invalid("the project scope needs a project")),
        }
    }

    /// The registries a write in `scope` may name a configuration from: a machine binding
    /// must not depend on one project's configuration.
    fn visible(&self, scope: WriteScope) -> Result<Registries, AdminError> {
        let project = match scope {
            WriteScope::Machine => None,
            WriteScope::Project => self.project,
        };
        Ok(Registries::load(self.home, project)?)
    }

    fn registries(&self) -> Result<Registries, AdminError> {
        Ok(Registries::load(self.home, self.project)?)
    }

    fn mutate(
        &self,
        scope: &Scope,
        change: impl FnOnce(&mut ClaimRegistry) -> Result<Change, RegistryError>,
    ) -> Result<Change, AdminError> {
        let done = scope.update(change)?;
        publish(scope, done)?;
        Ok(done)
    }

    /// Every configuration and binding: the machine's, then the project's when there is
    /// one (`resource backend list`).
    pub fn list(&self) -> Result<Value, AdminError> {
        let registries = self.registries()?;
        let view = |name: &str, registry: &ClaimRegistry| {
            json!({
                "scope": name,
                "configurations": registry.configurations.iter().map(|c| {
                    configuration_json(name, c, &registry.bindings_of(&c.id))
                }).collect::<Vec<_>>(),
                "namespaces": registry.namespaces,
                "sources": registry.sources,
            })
        };
        let mut scopes = vec![view("machine", &registries.machine)];
        if let Some((_, project)) = &registries.project {
            scopes.push(view("project", project));
        }
        Ok(json!({ "scopes": scopes }))
    }

    /// A configuration visible here (the project's first), the scope it is defined in,
    /// and what is bound to it.
    pub fn find(
        &self,
        id: &str,
    ) -> Result<(&'static str, BackendConfiguration, Vec<String>), AdminError> {
        find_in(&self.registries()?, id)
    }

    /// `resource backend show`.
    pub fn show(&self, id: &str) -> Result<Value, AdminError> {
        let (found_in, configuration, bindings) = self.find(id)?;
        Ok(configuration_json(found_in, &configuration, &bindings))
    }

    /// Add or update a configuration (`resource backend add`). Idempotent.
    pub fn add(&self, scope: WriteScope, request: &AddConfiguration) -> Result<Value, AdminError> {
        let id = &request.id;
        let mut configuration = BackendConfiguration::new(id, BackendKind::parse(&request.kind)?)?;
        for (key, value) in &request.settings {
            if configuration
                .settings
                .insert(key.clone(), value.clone())
                .is_some()
            {
                return Err(AdminError::invalid(format!(
                    "setting '{key}' is named more than once"
                )));
            }
        }
        if request.credential {
            configuration.credential = Some(BackendConfiguration::default_credential(id));
        }
        configuration.offline = request.offline;
        if configuration.kind == BackendKind::UpstashRedis {
            check_upstash_settings(&configuration)?;
        }
        // HS2-SC7B2V: a package is described by its approved code, and adding a
        // configuration never approves it: `plugin install` or `plugin trust` showed the
        // docs/38 §38.7 disclosure and recorded the consent.
        let package = if configuration.kind == BackendKind::External
            && package_id(&configuration).is_some()
        {
            configuration
                .validate()
                .map_err(|e| AdminError::invalid(e.to_string()))?;
            let manifest =
                configuration_manifest(self.home, &configuration).map_err(
                    |error| match &error {
                        ClaimError::Unsupported(why)
                            if why.contains("not approved") || why.contains("changed since") =>
                        {
                            AdminError::new("plugin_not_approved", why.clone())
                        }
                        _ => error.into(),
                    },
                )?;
            check_settings(&manifest, &configuration)?;
            Some(manifest)
        } else {
            None
        };
        let plugin = if configuration.kind == BackendKind::External && package.is_none() {
            let manifest = load_plugin(self.home, &configuration)?;
            check_settings(&manifest, &configuration)?;
            if self.trust == PluginTrust::RequireApproved {
                let state = approval_state(self.home, &manifest.id, &manifest.dir)?;
                if !matches!(state, ApprovalState::Approved { .. }) {
                    return Err(AdminError::new(
                        "plugin_not_approved",
                        format!(
                            "claim-backend plugin '{}' is not approved as it is now; review {} and run `hotsheet-cli resource plugin trust {}` on this machine first",
                            manifest.id,
                            manifest.dir.display(),
                            manifest.id
                        ),
                    ));
                }
            }
            Some(manifest)
        } else {
            None
        };
        let target = self.scope(scope)?;
        let change = self.mutate(&target, |r| r.upsert_configuration(configuration.clone()))?;
        // Adding a configuration approves its plugin as it is now; adding again never
        // re-trusts code that changed since (HS2-208RB1's rule, for claim backends).
        let approval = match &plugin {
            Some(manifest) => {
                if self.trust == PluginTrust::ApproveNew {
                    approve_if_new(self.home, &manifest.id, &manifest.dir)?;
                }
                Some(json!(approval_state(
                    self.home,
                    &manifest.id,
                    &manifest.dir
                )?))
            }
            None => package
                .as_ref()
                .map(|manifest| json!({ "state": "approved", "package": manifest.id })),
        };
        let (key, mut next_steps) = if request.credential {
            created_key(self.secrets, &configuration, change, request.no_key)
        } else {
            (json!(null), Vec::new())
        };
        if configuration.kind == BackendKind::UpstashRedis {
            next_steps.push(format!(
                "store the database's REST token: `hotsheet-cli resource backend secret {id} {TOKEN_SETTING}` with the token on standard input, then `hotsheet-cli resource backend test {id}`"
            ));
        }
        Ok(json!({
            "change": change,
            "configuration": configuration_json(target.name(), &configuration, &[]),
            "key": key,
            "plugin": approval,
            "next_steps": next_steps,
        }))
    }

    /// `resource backend remove`: refused (`in_use`) while anything in that scope is bound.
    pub fn remove(&self, scope: WriteScope, id: &str) -> Result<Value, AdminError> {
        validate_id(id, "configuration id")?;
        let change = self.mutate(&self.scope(scope)?, |r| r.remove_configuration(id))?;
        Ok(json!({ "change": change, "id": id }))
    }

    /// `resource backend test`: one cheap real call and a key-presence check.
    pub fn test(&self, id: &str) -> Result<TestReport, AdminError> {
        let (_, configuration, _) = self.find(id)?;
        Ok(test_configuration(
            self.home,
            self.project,
            &configuration,
            self.secrets,
        ))
    }

    /// `resource backend key --generate`: create the key unless one exists.
    pub fn generate_key(&self, id: &str) -> Result<Value, AdminError> {
        let (_, configuration, _) = self.find(id)?;
        let change = generate_key(self.secrets, &configuration)?;
        Ok(json!({ "change": change, "configuration": id }))
    }

    /// `resource backend key --import`: store a key exported from another machine.
    pub fn import_key(&self, id: &str, key: &str) -> Result<Value, AdminError> {
        let (_, configuration, _) = self.find(id)?;
        let change = import_key(self.secrets, &configuration, key)?;
        Ok(json!({ "change": change, "configuration": id }))
    }

    /// `resource backend key --export`: the stored key itself. Only the CLI's explicit
    /// export calls this; no server route does.
    pub fn export_key(&self, id: &str) -> Result<String, AdminError> {
        let (_, configuration, _) = self.find(id)?;
        Ok(export_key(self.secrets, &configuration)?)
    }

    /// `resource backend secret`: store or delete an Upstash token or a plugin secret.
    pub fn set_secret(
        &self,
        id: &str,
        key: &str,
        value: Option<&str>,
    ) -> Result<Value, AdminError> {
        let (_, configuration, _) = self.find(id)?;
        match configuration.kind {
            BackendKind::External => {
                let manifest = configuration_manifest(self.home, &configuration)?;
                let declared = manifest
                    .setting(key)
                    .is_some_and(|spec| spec.kind == crate::external::SettingType::Secret);
                if !declared {
                    return Err(AdminError::invalid(format!(
                        "plugin '{}' declares no secret setting '{key}'",
                        manifest.id
                    )));
                }
            }
            BackendKind::UpstashRedis => {
                if key != TOKEN_SETTING {
                    return Err(AdminError::invalid(format!(
                        "an upstash-redis backend keeps one secret, '{TOKEN_SETTING}'"
                    )));
                }
            }
            _ => {
                return Err(AdminError::invalid(format!(
                    "a {} backend has no secret settings",
                    configuration.kind.as_str()
                )));
            }
        }
        let account = crate::external::secret_account(id, key);
        let change = match value {
            None => {
                if self.secrets.delete(&account).map_err(secret_error)? {
                    Change::Removed
                } else {
                    Change::Absent
                }
            }
            Some(value) => {
                let value = value.trim_end_matches(['\r', '\n']);
                if value.is_empty() {
                    return Err(AdminError::invalid("the secret is empty"));
                }
                let previous = self.secrets.get(&account).map_err(secret_error)?;
                if previous.as_deref() == Some(value) {
                    Change::Unchanged
                } else {
                    self.secrets.set(&account, value).map_err(secret_error)?;
                    if previous.is_some() {
                        Change::Updated
                    } else {
                        Change::Created
                    }
                }
            }
        };
        Ok(json!({ "change": change, "configuration": id, "secret": key }))
    }

    /// `resource namespace bind`.
    pub fn bind_namespace(
        &self,
        scope: WriteScope,
        namespace: &str,
        backend: &str,
    ) -> Result<Value, AdminError> {
        let namespace = Namespace::parse(namespace)?;
        find_in(&self.visible(scope)?, backend)?;
        let change = self.mutate(&self.scope(scope)?, |r| {
            Ok(r.bind_namespace(namespace.as_str(), backend))
        })?;
        Ok(json!({ "change": change, "namespace": namespace, "configuration": backend }))
    }

    /// `resource namespace unbind`.
    pub fn unbind_namespace(
        &self,
        scope: WriteScope,
        namespace: &str,
    ) -> Result<Value, AdminError> {
        let change = self.mutate(&self.scope(scope)?, |r| Ok(r.unbind_namespace(namespace)))?;
        Ok(json!({ "change": change, "namespace": namespace }))
    }

    /// `resource source bind`: `source` is a checked source key (see [`source_key`]).
    pub fn bind_source(
        &self,
        scope: WriteScope,
        source: &str,
        target: &SourceTarget,
    ) -> Result<Value, AdminError> {
        let source = validate_source(source)?;
        let visible = self.visible(scope)?;
        let configuration = match target {
            SourceTarget::Backend(backend) => backend.clone(),
            SourceTarget::Like(like) => {
                visible
                    .source(std::slice::from_ref(like))?
                    .ok_or_else(|| {
                        AdminError::new("not_found", format!("source '{like}' is not bound"))
                    })?
                    .configuration
                    .id
            }
        };
        // HS2-3SJ8JX, HS2-VPZGJK: every kind serves ticket claims, provider connections
        // through `ticket_claims` and Git stores through `store_claims`.
        find_in(&visible, &configuration)?;
        let change = self.mutate(&self.scope(scope)?, |r| {
            Ok(r.bind_source(&source, &configuration))
        })?;
        Ok(json!({ "change": change, "source": source, "configuration": configuration }))
    }

    /// `resource source unbind`.
    pub fn unbind_source(&self, scope: WriteScope, source: &str) -> Result<Value, AdminError> {
        let source = validate_source(source)?;
        let change = self.mutate(&self.scope(scope)?, |r| Ok(r.unbind_source(&source)))?;
        Ok(json!({ "change": change, "source": source }))
    }
}

fn find_in(
    registries: &Registries,
    id: &str,
) -> Result<(&'static str, BackendConfiguration, Vec<String>), AdminError> {
    let (found_in, configuration) = registries
        .configuration(id)
        .ok_or_else(|| AdminError::new("not_found", format!("no configuration '{id}'")))?;
    let mut bindings = registries.machine.bindings_of(id);
    if let Some((_, project)) = &registries.project {
        bindings.extend(
            project
                .bindings_of(id)
                .into_iter()
                .map(|b| format!("project {b}")),
        );
    }
    Ok((found_in, configuration.clone(), bindings))
}

/// Commit a project registry that sits in a Hot Sheet store, so clones receive it.
fn publish(scope: &Scope, change: Change) -> Result<(), AdminError> {
    let Scope::Project { root } = scope else {
        return Ok(());
    };
    if matches!(change, Change::Unchanged | Change::Absent) {
        return Ok(());
    }
    if let Ok(store) = FsStore::open(root) {
        store
            .autocommit_paths("Update resource-claim configuration", &[scope.path()])
            .map_err(|error| {
                AdminError::new(
                    "storage",
                    format!("committing the store's claim configuration: {error}"),
                )
            })?;
    }
    Ok(())
}

/// The source key of a Git ticket store: its shared identity `store:<instanceId>`,
/// which every clone answers to (`resource source bind --store <path>`).
pub fn store_source_key(store: &Path) -> Result<String, AdminError> {
    let store = FsStore::open(store).map_err(|error| {
        AdminError::invalid(format!(
            "opening the ticket store at {}: {error}",
            store.display()
        ))
    })?;
    store.ensure_instance_id().map_err(|error| {
        AdminError::new("storage", format!("reading the store identity: {error}"))
    })?;
    hotsheet_ticketing::claim_backends::git_store_sources(&store)
        .into_iter()
        .next()
        .ok_or_else(|| AdminError::invalid("the store has no identity"))
}

/// Parse `fail-closed` / `provisional` (underscores and case accepted).
pub fn parse_offline(text: &str) -> Result<OfflinePolicy, AdminError> {
    match text.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "fail-closed" => Ok(OfflinePolicy::FailClosed),
        "provisional" => Ok(OfflinePolicy::Provisional),
        other => Err(AdminError::invalid(format!(
            "offline is fail-closed or provisional, not '{other}'"
        ))),
    }
}

/// HS2-EWGPTZ: a configuration created with a credential gets its key at once, so the
/// first machine can claim without a second step. A configuration that already existed
/// keeps its key (it may have been imported), and an unavailable credential store does
/// not fail the add: the answer names the commands that finish it.
pub fn created_key<S: SecretStore>(
    secrets: &S,
    configuration: &BackendConfiguration,
    change: Change,
    skipped: bool,
) -> (Value, Vec<String>) {
    let id = &configuration.id;
    if skipped {
        return (
            json!({ "status": "skipped" }),
            vec![format!("import the key: {}", key_next_step(id))],
        );
    }
    if change != Change::Created {
        return (
            json!({ "status": "kept" }),
            vec![format!(
                "unless this machine already has the key: {}",
                key_next_step(id)
            )],
        );
    }
    match generate_key(secrets, configuration) {
        Ok(change) => (
            json!({ "status": "ready", "change": change }),
            vec![format!(
                "copy the key to every other machine that shares this configuration: `hotsheet-cli resource backend key {id} --export` here, `hotsheet-cli resource backend key {id} --import` there"
            )],
        ),
        Err(error) => (
            json!({ "status": "unavailable", "error": format!("{}: {error}", error.code()) }),
            vec![key_next_step(id)],
        ),
    }
}

#[cfg(test)]
#[path = "admin_tests.rs"]
mod tests;
