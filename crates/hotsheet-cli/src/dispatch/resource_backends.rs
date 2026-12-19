//! `hotsheet-cli resource backend|namespace|source`: claim backend configurations and
//! their bindings (HS2-JJWESD, `docs/36-resource-claims.md` §36.13). Every command is
//! idempotent, prints JSON, and needs no running server. The registry lives in
//! `hotsheet_ticketing::claim_backends`; keys live in the OS credential store.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use hotsheet_resource_claims::admin::{
    AddConfiguration, AdminError, BackendAdmin, SourceTarget, WriteScope, parse_offline,
    store_source_key,
};
use hotsheet_resource_claims::external::{approval_state, approve, load_all, plugin_root};
use hotsheet_ticketing::OsKeychain;
use hotsheet_ticketing::claim_backends::validate_source;
use hotsheet_ticketing::secrets::ScopedOsKeychain;
use serde_json::{Value, json};

#[derive(Args, Clone, Default)]
pub(crate) struct ScopeArg {
    /// Keep this in the project's checked-in registry
    /// (`<dir>/.hotsheet2/resource-claims.json`) instead of the machine's. A ticket store
    /// directory is a project too, so its binding reaches every clone.
    #[arg(long, value_name = "DIR")]
    project: Option<PathBuf>,
}

#[derive(Subcommand)]
pub(crate) enum BackendCmd {
    /// Add or update a configuration (idempotent).
    Add {
        id: String,
        /// `local`, `git-ref`, `upstash-redis`, or `external`.
        #[arg(long)]
        kind: String,
        /// Non-secret `key=value` setting (repeatable). `local` takes none.
        /// `git-ref` accepts `remote` and `repository`. `upstash-redis` requires `url`
        /// and accepts `prefix`. `external` uses `plugin` and non-secret settings from its manifest.
        #[arg(long = "setting", value_name = "KEY=VALUE")]
        settings: Vec<String>,
        /// Keep a key for metadata codecs in the OS credential store under
        /// `resource-claims.<id>` (see `resource backend key`).
        #[arg(long)]
        credential: bool,
        /// With `--credential`, do not generate the key when the configuration is created:
        /// this machine will import the key another machine exported (HS2-EWGPTZ).
        #[arg(long, requires = "credential")]
        no_key: bool,
        /// Unreachable backend policy. `fail-closed` is the default.
        /// Git-ref also supports `provisional`.
        #[arg(long, default_value = "fail-closed")]
        offline: String,
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// List the configurations and bindings of the machine (and the project).
    List {
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// Show one configuration and what is bound to it.
    Show {
        id: String,
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// Make one cheap real call to the backend and check its key is present.
    Test {
        id: String,
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// Remove a configuration. Refused while anything is bound to it.
    Remove {
        id: String,
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// Store an Upstash REST token or an external plugin secret in the OS credential store.
    /// The value is read from standard input and kept out of command output (HS2-322ZSZ).
    Secret {
        id: String,
        /// `token` for Upstash, or the plugin setting declared `type = "secret"` in its manifest.
        key: String,
        /// Remove the stored secret instead.
        #[arg(long)]
        delete: bool,
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// Put the configuration's key in the OS credential store, or copy it out.
    Key {
        id: String,
        /// Create a new key unless one exists.
        #[arg(long, conflicts_with_all = ["import", "export"])]
        generate: bool,
        /// Store a key exported from another machine, read from standard input.
        #[arg(long, conflicts_with = "export")]
        import: bool,
        /// Print the stored key so another machine can import it.
        #[arg(long)]
        export: bool,
        #[command(flatten)]
        scope: ScopeArg,
    },
}

/// `resource plugin`: the external claim-backend plugins on this machine (HS2-322ZSZ).
#[derive(Subcommand)]
pub(crate) enum PluginCmd {
    /// List plugins under `<HOTSHEET_HOME>/claim-backends/`, their approval, and any that
    /// failed to load.
    List,
    /// Approve a plugin as it is now. Review its directory first: approval covers exactly
    /// the files that exist, and any change needs approving again.
    Trust { id: String },
}

#[derive(Subcommand)]
pub(crate) enum NamespaceCmd {
    /// Serve a resource namespace through a configuration.
    Bind {
        namespace: String,
        #[arg(long)]
        backend: String,
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// Return a namespace to the machine's local backend.
    Unbind {
        namespace: String,
        #[command(flatten)]
        scope: ScopeArg,
    },
}

#[derive(Subcommand)]
pub(crate) enum SourceCmd {
    /// Route the ticket claims of a data source through a configuration.
    Bind {
        /// A connection id, or `store:<instanceId>`. Omit it with `--store`.
        source: Option<String>,
        /// A Git ticket store; binds its shared identity `store:<instanceId>`, which
        /// every clone of the store answers to.
        #[arg(long, value_name = "PATH", conflicts_with = "source")]
        store: Option<PathBuf>,
        /// The configuration to use.
        #[arg(long, required_unless_present = "like", conflicts_with = "like")]
        backend: Option<String>,
        /// Use the configuration another source is already bound to.
        #[arg(long, value_name = "SOURCE")]
        like: Option<String>,
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// Stop routing a data source's ticket claims through a configuration.
    Unbind {
        source: Option<String>,
        #[arg(long, value_name = "PATH", conflicts_with = "source")]
        store: Option<PathBuf>,
        #[command(flatten)]
        scope: ScopeArg,
    },
    /// Show the process claim of one provider ticket through its connection's bound
    /// backend, as JSON (HS2-3SJ8JX). The holder label is decrypted when this machine has
    /// the configuration's key. `provisional`, `conflict` and `automatic_handoff_safe`
    /// say whether the claim can be trusted.
    Status {
        /// The provider connection id.
        connection: String,
        /// The ticket's native id (an issue number or key).
        native_id: String,
        /// Mark this worker's own claim and include its local provisional or conflict
        /// state. Falls back to `HOTSHEET_WORKER_ID`.
        #[arg(long)]
        worker: Option<String>,
        #[command(flatten)]
        scope: ScopeArg,
    },
}

impl ScopeArg {
    pub(crate) fn project(&self) -> Option<PathBuf> {
        self.project.clone()
    }

    fn write_scope(&self) -> WriteScope {
        if self.project.is_some() {
            WriteScope::Project
        } else {
            WriteScope::Machine
        }
    }
}

fn home() -> PathBuf {
    hotsheet_plugins::hotsheet_home()
}

fn print(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn admin_error(error: AdminError) -> anyhow::Error {
    anyhow!("{error}")
}

/// Run one step of the shared workflow (`hotsheet_resource_claims::admin`, HS2-VXGJTD)
/// with this machine's credential store, scoped like the command.
fn with_admin<T>(
    scope: &ScopeArg,
    run: impl FnOnce(&BackendAdmin<'_, ScopedOsKeychain>) -> Result<T, AdminError>,
) -> Result<T> {
    let home = home();
    let secrets = OsKeychain::at(&home);
    let admin = BackendAdmin::new(&home, scope.project.as_deref(), &secrets);
    run(&admin).map_err(admin_error)
}

fn read_stdin(limit: u64, what: &str) -> Result<String> {
    let mut value = String::new();
    std::io::stdin()
        .take(limit)
        .read_to_string(&mut value)
        .with_context(|| format!("reading {what} from standard input"))?;
    Ok(value)
}

pub(crate) fn backend(cmd: BackendCmd) -> Result<()> {
    match cmd {
        BackendCmd::Add {
            id,
            kind,
            settings,
            credential,
            no_key,
            offline,
            scope,
        } => {
            let mut pairs: Vec<(String, String)> = Vec::new();
            for entry in &settings {
                let (key, value) = entry
                    .split_once('=')
                    .ok_or_else(|| anyhow!("--setting takes key=value"))?;
                if pairs.iter().any(|(k, _)| k == key) {
                    bail!("--setting names '{key}' more than once");
                }
                pairs.push((key.to_owned(), value.to_owned()));
            }
            let request = AddConfiguration {
                id,
                kind,
                settings: pairs,
                credential,
                no_key,
                offline: parse_offline(&offline).map_err(|e| anyhow!("{e} (--offline)"))?,
            };
            print(&with_admin(&scope, |admin| {
                admin.add(scope.write_scope(), &request)
            })?)
        }
        BackendCmd::List { scope } => print(&with_admin(&scope, |admin| admin.list())?),
        BackendCmd::Show { id, scope } => print(&with_admin(&scope, |admin| admin.show(&id))?),
        BackendCmd::Test { id, scope } => {
            let report = with_admin(&scope, |admin| admin.test(&id))?;
            print(&serde_json::to_value(&report)?)?;
            if !report.ok {
                bail!(
                    "{}",
                    report
                        .error
                        .clone()
                        .unwrap_or_else(|| format!("configuration '{id}' is not ready"))
                );
            }
            Ok(())
        }
        BackendCmd::Remove { id, scope } => print(&with_admin(&scope, |admin| {
            admin.remove(scope.write_scope(), &id)
        })?),
        BackendCmd::Secret {
            id,
            key,
            delete,
            scope,
        } => {
            // Check the configuration exists before reading standard input.
            with_admin(&scope, |admin| admin.find(&id))?;
            let value = if delete {
                None
            } else {
                Some(read_stdin(8192, "the secret")?)
            };
            print(&with_admin(&scope, |admin| {
                admin.set_secret(&id, &key, value.as_deref())
            })?)
        }
        BackendCmd::Key {
            id,
            generate,
            import,
            export,
            scope,
        } => {
            if export {
                println!("{}", with_admin(&scope, |admin| admin.export_key(&id))?);
                return Ok(());
            }
            if import {
                with_admin(&scope, |admin| admin.find(&id))?;
                let key = read_stdin(1024, "the key")?;
                print(&with_admin(&scope, |admin| admin.import_key(&id, &key))?)
            } else if generate {
                print(&with_admin(&scope, |admin| admin.generate_key(&id))?)
            } else {
                bail!("pass --generate, --import, or --export");
            }
        }
    }
}

pub(crate) fn namespace(cmd: NamespaceCmd) -> Result<()> {
    match cmd {
        NamespaceCmd::Bind {
            namespace,
            backend,
            scope,
        } => print(&with_admin(&scope, |admin| {
            admin.bind_namespace(scope.write_scope(), &namespace, &backend)
        })?),
        NamespaceCmd::Unbind { namespace, scope } => print(&with_admin(&scope, |admin| {
            admin.unbind_namespace(scope.write_scope(), &namespace)
        })?),
    }
}

pub(crate) fn source_key(source: Option<String>, store: Option<&Path>) -> Result<String> {
    if let Some(store) = store {
        return store_source_key(store).map_err(admin_error);
    }
    let source = source.ok_or_else(|| anyhow!("name a source or pass --store <path>"))?;
    validate_source(&source).map_err(|e| anyhow!("{}: {e}", e.code()))
}

fn claim_error(e: hotsheet_resource_claims::ClaimError) -> anyhow::Error {
    anyhow!("{}: {e}", e.code())
}

pub(crate) fn plugin(cmd: PluginCmd) -> Result<()> {
    let root = plugin_root(&home());
    match cmd {
        PluginCmd::List => {
            let (plugins, load_errors) = load_all(&root);
            let mut listed = Vec::new();
            for manifest in &plugins {
                let approval =
                    approval_state(&home(), &manifest.id, &manifest.dir).map_err(claim_error)?;
                listed.push(json!({
                    "id": manifest.id,
                    "display_name": manifest.display_name,
                    "directory": manifest.dir,
                    "capabilities": manifest.capabilities(),
                    "settings": manifest.settings,
                    "approval": approval,
                }));
            }
            print(&json!({
                "directory": root,
                "plugins": listed,
                "load_errors": load_errors,
            }))
        }
        PluginCmd::Trust { id } => {
            let (plugins, load_errors) = load_all(&root);
            let Some(manifest) = plugins.iter().find(|m| m.id == id) else {
                let why = load_errors
                    .iter()
                    .find(|e| e.contains(&id))
                    .cloned()
                    .unwrap_or_else(|| format!("expected {}", root.join(&id).display()));
                bail!("not_found: no loadable claim-backend plugin '{id}' ({why})");
            };
            let change = approve(&home(), &manifest.id, &manifest.dir).map_err(claim_error)?;
            let state =
                approval_state(&home(), &manifest.id, &manifest.dir).map_err(claim_error)?;
            print(&json!({ "change": change, "id": id, "approval": state }))
        }
    }
}

pub(crate) fn source(cmd: SourceCmd) -> Result<()> {
    match cmd {
        SourceCmd::Bind {
            source,
            store,
            backend,
            like,
            scope,
        } => {
            let key = source_key(source, store.as_deref())?;
            let target = match (backend, like) {
                (Some(backend), _) => SourceTarget::Backend(backend),
                (None, Some(like)) => SourceTarget::Like(like),
                (None, None) => bail!("pass --backend <id> or --like <source>"),
            };
            print(&with_admin(&scope, |admin| {
                admin.bind_source(scope.write_scope(), &key, &target)
            })?)
        }
        SourceCmd::Status {
            connection,
            native_id,
            worker,
            scope,
        } => super::provider_claims::status(
            &connection,
            &native_id,
            worker
                .or_else(|| std::env::var("HOTSHEET_WORKER_ID").ok())
                .as_deref(),
            scope.project.as_deref(),
        ),
        SourceCmd::Unbind {
            source,
            store,
            scope,
        } => {
            let key = source_key(source, store.as_deref())?;
            print(&with_admin(&scope, |admin| {
                admin.unbind_source(scope.write_scope(), &key)
            })?)
        }
    }
}
