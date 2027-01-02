//! `hotsheet-cli plugin` for code-bearing plugins (docs/38, HS2-XY0VTN): the headless
//! path to install, trust, verify, list and remove plugins that run as separate
//! executables. They share `<HOTSHEET_HOME>/plugins/<id>/` with AI-tool data plugins; a
//! manifest with an `[executable]` table is code-bearing.
//!
//! Installing is the consent step: the disclosure shows the executable, its digest, its
//! capabilities and the secrets it asks for, and confirming records the approval. Any
//! later change to the plugin's files needs `plugin trust <id>` again.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::manifest::{MANIFEST_FILE, SettingKind};
use crate::project::ProjectPlugin;
use crate::trust::SignerReview;
use crate::{CodePluginManifest, HostConfig, PluginHost, TrustError, TrustStore};
use anyhow::{Context, Result, bail};
use hotsheet_plugin_protocol::diagnostics::{self, method};
use hotsheet_plugin_protocol::ticket_source::CAPABILITY as TICKET_SOURCE_CAPABILITY;
use hotsheet_plugin_protocol::{Transport, code, v1};

mod ai_drive;
mod claim_backend;
mod notifier;
mod ticket_source;

/// A capability's account-free conformance check, run on each negotiated transport.
type Conformance = fn(&Arc<PluginHost>, &str) -> Result<(), String>;

/// A code-bearing plugin directory under the machine plugin root.
pub struct Installed {
    pub dir: PathBuf,
    pub manifest: Result<CodePluginManifest, String>,
}

/// Every code-bearing plugin under `root`, sorted by directory.
pub fn installed(root: &Path) -> Vec<Installed> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<Installed> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| hotsheet_plugins::is_code_bearing_dir(dir))
        .map(|dir| Installed {
            manifest: CodePluginManifest::load(&dir),
            dir,
        })
        .collect();
    found.sort_by(|a, b| a.dir.cmp(&b.dir));
    found
}

/// The installed code-bearing plugin `id`, if any.
pub fn find(root: &Path, id: &str) -> Option<(PathBuf, CodePluginManifest)> {
    if !crate::manifest::is_valid_plugin_id(id) {
        return None;
    }
    let dir = root.join(id);
    if !hotsheet_plugins::is_code_bearing_dir(&dir) {
        return None;
    }
    CodePluginManifest::load(&dir)
        .ok()
        .map(|manifest| (dir, manifest))
}

/// The first-party plugin installed with this CLI must match a machine approval before it
/// can receive an existing provider connection. A separately installed plugin of the same
/// id does not select the runtime unless its approved bytes match the packaged copy.
pub fn trusted_packaged_ticket_source(home: &Path, id: &str) -> Option<Arc<PluginHost>> {
    PluginHost::approved_installed_ticket_source(
        home,
        "hotsheet-cli",
        env!("CARGO_PKG_VERSION"),
        id,
    )
}

/// `trusted`, `not trusted`, `changed since trusted`, a signer refusal, or why trust could
/// not be read.
pub fn trust_state(store: &TrustStore, id: &str, dir: &Path) -> String {
    match store.check(id, dir) {
        Ok(()) => "trusted".to_string(),
        Err(error) => error.state(),
    }
}

/// A third-party package reviewed for consent (HS2-CVX05G, HS2-A14SKY): the disclosure,
/// the digest it names and its signer review, all from one read of the files.
pub struct Reviewed {
    pub disclosure: String,
    pub digest: String,
    pub signer: SignerReview,
}

impl Reviewed {
    /// Whether consent may proceed: `Err` carries the refusal the disclosure already
    /// named. A changed signer proceeds only with `accept_new_signer`.
    pub fn consentable(&self, id: &str, accept_new_signer: bool) -> Result<(), TrustError> {
        if let Some(refusal) = self.signer.refusal(id) {
            return Err(refusal);
        }
        match self.signer.signer_change(id) {
            Some(change) if !accept_new_signer => Err(change),
            _ => Ok(()),
        }
    }
}

/// The trust disclosure shown by `info`.
pub fn describe(
    store: &TrustStore,
    manifest: &CodePluginManifest,
    dir: &Path,
    trust: Option<&str>,
) -> String {
    match review(store, manifest, dir, trust) {
        Ok(reviewed) => reviewed.disclosure,
        Err(e) => describe_reviewed(manifest, dir, trust, &format!("! {e}"), "third-party", None),
    }
}

/// The disclosure for `dir` together with the digest it names and its signer, hashed once
/// (HS2-CVX05G). The caller approves exactly that digest, so files changed while the person
/// reads the disclosure are never trusted; the signer is checked again under the approval
/// lock.
pub fn review(
    store: &TrustStore,
    manifest: &CodePluginManifest,
    dir: &Path,
    trust: Option<&str>,
) -> Result<Reviewed> {
    let review = store
        .review(&manifest.id, dir)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let signer_line = review.signer.describe(&manifest.id);
    let disclosure = describe_reviewed(
        manifest,
        dir,
        trust,
        &review.digest,
        &review.signer.provenance(),
        Some(&signer_line),
    );
    Ok(Reviewed {
        disclosure,
        digest: review.digest,
        signer: review.signer,
    })
}

/// The refusal when a package's files differ from the digest the person was shown
/// (HS2-CVX05G).
pub fn changed_after_review(id: &str, reviewed: &str, current: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "plugin '{id}' changed after it was shown (reviewed {reviewed}, now {current}); \
         nothing was trusted. Review it again."
    )
}

/// Format the same disclosure for an already hashed package.
pub fn describe_reviewed(
    manifest: &CodePluginManifest,
    dir: &Path,
    trust: Option<&str>,
    digest: &str,
    provenance: &str,
    signer: Option<&str>,
) -> String {
    use std::fmt::Write;
    let program = manifest
        .resolve_program(dir)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|e| format!("! {e}"));
    let settings: Vec<String> = manifest
        .settings
        .iter()
        .map(|s| {
            let kind = match s.kind {
                SettingKind::String => "text",
                SettingKind::Secret => "secret",
                SettingKind::Choice => "choice",
            };
            let required = if s.required { ", required" } else { "" };
            format!("{} ({kind}{required})", s.key)
        })
        .collect();
    let mut s = String::new();
    let _ = writeln!(s, "  id:           {}", manifest.id);
    let _ = writeln!(
        s,
        "  name:         {} {}",
        manifest.display_name, manifest.version
    );
    let _ = writeln!(
        s,
        "  kind:         code-bearing plugin (runs as a separate program)"
    );
    let _ = writeln!(s, "  provenance:   {provenance}");
    if let Some(signer) = signer {
        s.push_str(&format!("  signer:       {signer}\n"));
    }
    let _ = writeln!(s, "  capabilities: {}", manifest.capabilities.join(", "));
    let _ = writeln!(
        s,
        "  runs:         {program} {}",
        manifest.executable.args.join(" ")
    );
    let _ = writeln!(
        s,
        "  settings:     {}",
        if settings.is_empty() {
            "(none)".to_string()
        } else {
            settings.join(", ")
        }
    );
    let _ = writeln!(s, "  digest:       {digest}");
    if let Some(trust) = trust {
        let _ = writeln!(s, "  trust:        {trust}");
    }
    let _ = write!(
        s,
        "  note:         it runs with your user's privileges and is not sandboxed (HS2-SA5KGZ)"
    );
    s
}

/// Reads and validates the manifest of a source directory whose name may differ from
/// the plugin id.
pub fn read_source(src: &Path) -> Result<CodePluginManifest> {
    let text = std::fs::read_to_string(src.join(MANIFEST_FILE))
        .with_context(|| format!("reading {}", src.join(MANIFEST_FILE).display()))?;
    let id = text
        .parse::<toml::Table>()
        .ok()
        .and_then(|t| t.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .context("the manifest has no id")?;
    CodePluginManifest::parse(&text, &id).map_err(anyhow::Error::msg)
}

/// Copies `src` into `dest_root/<id>` (replacing an earlier install of the same plugin)
/// and records its approval. The caller has shown the disclosure naming `reviewed` and has
/// consent: a source or copy whose digest is not `reviewed` is refused and nothing is
/// installed or trusted (HS2-CVX05G). A refused signature, or a signer other than the
/// pinned one without `accept_new_signer`, is refused before an earlier install is
/// replaced (HS2-A14SKY).
pub fn install(
    src: &Path,
    dest_root: &Path,
    store: &TrustStore,
    reviewed: &str,
    accept_new_signer: bool,
) -> Result<String> {
    let manifest = read_source(src)?;
    let id = manifest.id.clone();
    if hotsheet_plugins::builtin_plugins()
        .iter()
        .any(|p| p.id() == id)
    {
        bail!("'{id}' is the id of a built-in plugin");
    }
    let dest = dest_root.join(&id);
    if dest.exists() && !hotsheet_plugins::is_code_bearing_dir(&dest) {
        bail!(
            "an AI-tool plugin '{id}' is already installed at {}; remove it first",
            dest.display()
        );
    }
    manifest
        .resolve_program(src)
        .map_err(anyhow::Error::msg)
        .context("the plugin cannot run here")?;
    // Bounded like approval itself: too many files or bytes is refused before copying.
    let source = TrustStore::digest(src).map_err(|e| anyhow::anyhow!("{e}"))?;
    if source != reviewed {
        return Err(changed_after_review(&id, reviewed, &source));
    }
    validate_package_files(src)?;

    std::fs::create_dir_all(dest_root)
        .with_context(|| format!("creating {}", dest_root.display()))?;
    let staging = dest_root.join(format!(".install-{id}"));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)
            .with_context(|| format!("clearing {}", staging.display()))?;
    }
    copy_tree(src, &staging)?;
    // The copy must load and resolve exactly as the source did.
    CodePluginManifest::parse(&std::fs::read_to_string(staging.join(MANIFEST_FILE))?, &id)
        .map_err(anyhow::Error::msg)?
        .resolve_program(&staging)
        .map_err(anyhow::Error::msg)
        .context("the installed copy cannot run")?;
    // The source can change while it is copied: the copy itself must be what was reviewed
    // before it replaces an earlier install.
    let copied = match store.review(&id, &staging) {
        Ok(review) => review,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging); // reason: the refusal below is the outcome; a leftover staging dir is cleared by the next install
            return Err(anyhow::anyhow!("{e}"));
        }
    };
    if copied.digest != reviewed {
        let _ = std::fs::remove_dir_all(&staging); // reason: the refusal below is the outcome; a leftover staging dir is cleared by the next install
        return Err(changed_after_review(&id, reviewed, &copied.digest));
    }
    let refusal = copied.signer.refusal(&id).or_else(|| {
        copied
            .signer
            .signer_change(&id)
            .filter(|_| !accept_new_signer)
    });
    if let Some(refusal) = refusal {
        let _ = std::fs::remove_dir_all(&staging); // reason: the refusal below is the outcome; a leftover staging dir is cleared by the next install
        bail!("{refusal}");
    }
    if dest.exists() {
        std::fs::remove_dir_all(&dest).with_context(|| format!("replacing {}", dest.display()))?;
    }
    std::fs::rename(&staging, &dest)
        .with_context(|| format!("installing into {}", dest.display()))?;
    store
        .approve_consented(&id, &dest, reviewed, accept_new_signer)
        .map_err(|e| match e {
            crate::TrustError::Changed {
                approved, current, ..
            } => changed_after_review(&id, &approved, &current),
            other => anyhow::anyhow!("{other}"),
        })?;
    Ok(id)
}

/// A reviewed package contains real files and directories only.
pub fn validate_package_files(dir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            bail!(
                "{} is a symbolic link; a plugin directory must hold real files",
                entry.path().display()
            );
        }
        if kind.is_dir() {
            validate_package_files(&entry.path())?;
        } else if !kind.is_file() {
            bail!("plugin package contains a non-file entry");
        }
    }
    Ok(())
}

/// Copies a directory tree. `std::fs::copy` keeps each file's permissions, so an
/// executable stays executable.
fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest).with_context(|| format!("creating {}", dest.display()))?;
    for entry in std::fs::read_dir(src).with_context(|| format!("reading {}", src.display()))? {
        let entry = entry?;
        let target = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .with_context(|| format!("copying {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// The outcome of a live verification.
#[derive(Default)]
pub struct Verification {
    /// Problems that fail verification.
    pub issues: Vec<String>,
    /// Facts worth showing (transports spoken, optional ones missing).
    pub notes: Vec<String>,
}

/// Starts the trusted plugin once per transport and checks it answers. JSON is required;
/// protobuf is optional. Supported capabilities get their own read-only conformance
/// checks on each negotiated transport.
pub fn verify_live(home: &Path, dir: &Path, manifest: &CodePluginManifest) -> Verification {
    verify_registered(home, dir, manifest, &|host| host.register(dir))
}

/// HS2-4V38T2: [`verify_live`] for project `project`'s package, registered through
/// [`PluginHost::register_project`] so it runs only under this machine's project approval.
pub fn verify_project_live(home: &Path, project: &Path, plugin: &ProjectPlugin) -> Verification {
    let id = plugin.manifest.id.clone();
    verify_registered(home, &plugin.dir, &plugin.manifest, &|host| {
        host.register_project(project, &id)
    })
}

type Register<'a> = &'a dyn Fn(&PluginHost) -> Result<String, String>;

fn verify_registered(
    home: &Path,
    dir: &Path,
    manifest: &CodePluginManifest,
    register: Register<'_>,
) -> Verification {
    let mut out = Verification::default();
    if let Err(e) = manifest.resolve_program(dir) {
        out.issues.push(e);
        return out;
    }
    let has_diagnostics = manifest
        .capabilities
        .iter()
        .any(|c| c == diagnostics::CAPABILITY);
    let has = |capability: &str| manifest.capabilities.iter().any(|c| c == capability);
    // HS2-FDNC72: an ai_drive plugin gets its own conformance, as a ticket source does.
    let conformance: Option<(&str, Conformance)> = if has(TICKET_SOURCE_CAPABILITY) {
        Some(("ticket-source", ticket_source::check))
    } else if has(hotsheet_plugin_protocol::ai_drive::CAPABILITY) {
        Some(("ai_drive", ai_drive::check))
    } else if has(hotsheet_plugin_protocol::notifier::CAPABILITY) {
        // HS2-4JVJEV: Describe, plus a Deliver refusal that sends nothing.
        Some(("notifier", notifier::check))
    } else if has(hotsheet_plugin_protocol::claim_backend::CAPABILITY) {
        // HS2-EPAEFN: every operation without a configuration is refused, nothing claimed.
        Some(("claim_backend", claim_backend::check))
    } else {
        None
    };
    for transport in [Transport::Json, Transport::Protobuf] {
        let mut config = HostConfig::new(
            home.to_path_buf(),
            "hotsheet-cli",
            env!("CARGO_PKG_VERSION"),
        );
        config.transports = vec![transport];
        config.default_deadline = Duration::from_secs(10);
        let host = PluginHost::new(config);
        let key = match register(&host) {
            Ok(key) => key,
            Err(e) => {
                out.issues.push(e);
                return out;
            }
        };
        let result = if let Some((_, check)) = conformance {
            match host.start(&key) {
                Ok(_) => {}
                Err(error) => {
                    if transport == Transport::Json {
                        out.issues.push(format!("over json (required): {error}"));
                    } else {
                        out.notes
                            .push(format!("does not speak protobuf (optional): {error}"));
                    }
                    host.shutdown_all();
                    continue;
                }
            }
            check(&host, &key).and_then(|()| {
                if has_diagnostics {
                    check_transport(&host, &key, true)
                } else {
                    Ok(())
                }
            })
        } else {
            check_transport(&host, &key, has_diagnostics)
        };
        match (result, conformance) {
            (Ok(()), Some((name, _))) => out.notes.push(format!(
                "speaks {} and passed {name} conformance",
                transport.name(),
            )),
            (Ok(()), None) => out.notes.push(format!("speaks {}", transport.name())),
            (Err(e), Some(_)) => out.issues.push(format!("over {}: {e}", transport.name())),
            (Err(e), None) if transport == Transport::Json => {
                out.issues.push(format!("over json (required): {e}"));
            }
            (Err(e), None) => out
                .notes
                .push(format!("does not speak protobuf (optional): {e}")),
        }
        host.shutdown_all();
    }
    out
}

fn check_transport(host: &Arc<PluginHost>, id: &str, has_diagnostics: bool) -> Result<(), String> {
    let echo = host.call::<_, v1::EchoResponse>(
        id,
        method::ECHO,
        &v1::EchoRequest {
            text: "hotsheet verify".into(),
            data: (0..=255).collect(),
        },
        None,
    );
    if !has_diagnostics {
        // Any well-formed answer, including `unsupported`, proves the transport works.
        return match echo {
            Ok(_) => Ok(()),
            Err(e) if e.code == code::UNSUPPORTED => Ok(()),
            Err(e) => Err(e.to_string()),
        };
    }
    let echo = echo.map_err(|e| e.to_string())?;
    if echo.text != "hotsheet verify" || echo.data != (0..=255).collect::<Vec<u8>>() {
        return Err("diagnostics.Echo changed the payload".to_string());
    }
    let stream = host
        .stream::<_, v1::CountItem, v1::CountResponse>(
            id,
            method::COUNT,
            &v1::CountRequest { count: 100 },
            Some(Duration::from_secs(10)),
        )
        .map_err(|e| e.to_string())?;
    let mut stream = stream;
    let seqs: Result<Vec<u64>, _> = stream.by_ref().map(|item| item.map(|i| i.seq)).collect();
    let seqs = seqs.map_err(|e| e.to_string())?;
    let done = stream.finish().map_err(|e| e.to_string())?;
    if seqs != (0..100).collect::<Vec<_>>() || done.sent != 100 {
        return Err("diagnostics.Count streamed the wrong items".to_string());
    }
    Ok(())
}
