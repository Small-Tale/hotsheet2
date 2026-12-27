//! Project-scoped code-bearing plugins (HS2-4V38T2, docs/38 §38.7.1): packages under
//! `<project>/.hotsheet2/plugins/<id>/`. They arrive through a clone, so they are a
//! collaborator's untrusted code:
//!
//! - discovery never lets one shadow a built-in, first-party or machine-installed id;
//! - a package that is, holds or sits behind a symbolic link, or resolves outside the
//!   project, is refused;
//! - a package runs only with a per-machine approval of its digest, recorded in the
//!   machine home (never in the repository) and keyed by the canonical project directory
//!   plus the id, so approving `foo` in one checkout approves nothing in another;
//! - the digest is rechecked before every spawn, so a repository update that changes any
//!   byte refuses to start until the person trusts it again.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use hotsheet_sync::files;
use hotsheet_ticketing::FileLock;
use serde::{Deserialize, Serialize};

use crate::code_plugin::validate_package_files;
use crate::manifest::{CodePluginManifest, MANIFEST_FILE, is_valid_plugin_id};
use crate::trust::{TrustError, TrustStore};

/// The project plugin directory, relative to the project root.
pub const PROJECT_PLUGINS_DIR: &str = ".hotsheet2/plugins";

/// The project approvals file, relative to the machine's Hot Sheet home. It is separate
/// from [`crate::trust::APPROVALS_FILE`] so a project package can never satisfy, replace or
/// revoke a machine approval of the same id.
pub const PROJECT_APPROVALS_FILE: &str = "plugins/project-approvals.json";

/// Ids of the first-party code-bearing packages that ship with Hot Sheet. A project
/// package may not use one even when no install of it is present on this machine.
pub const FIRST_PARTY_CODE_IDS: &[&str] = &[
    "github",
    "gitlab",
    "jira",
    crate::manifest::PACKAGED_AI_DRIVE_ID,
    crate::manifest::PACKAGED_NOTIFIER_ID,
    crate::manifest::PACKAGED_CLAIM_BACKEND_ID,
];

const SCHEMA: u32 = 1;

/// The provenance label every project consent shows.
pub fn provenance(project: &Path) -> String {
    format!(
        "project-provided (from {}, unsigned; a collaborator's code, not installed by you)",
        project.join(PROJECT_PLUGINS_DIR).display()
    )
}

/// A loadable project package.
#[derive(Clone, Debug)]
pub struct ProjectPlugin {
    pub dir: PathBuf,
    pub manifest: CodePluginManifest,
}

/// A project directory entry that was refused, with why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedProjectPlugin {
    pub path: PathBuf,
    pub reason: String,
}

/// What [`discover`] found under one project.
#[derive(Clone, Debug, Default)]
pub struct ProjectDiscovery {
    /// The canonical project root, when the project exists.
    pub project: Option<PathBuf>,
    pub plugins: Vec<ProjectPlugin>,
    pub skipped: Vec<SkippedProjectPlugin>,
}

impl ProjectDiscovery {
    /// The loadable package `id`.
    pub fn find(&self, id: &str) -> Option<&ProjectPlugin> {
        self.plugins.iter().find(|p| p.manifest.id == id)
    }

    /// Why `id` is not loadable, when a directory of that name was refused.
    pub fn skipped_reason(&self, id: &str) -> Option<&str> {
        self.skipped
            .iter()
            .find(|s| s.path.file_name().and_then(|n| n.to_str()) == Some(id))
            .map(|s| s.reason.as_str())
    }
}

/// Every id a project package may not take: built-in AI tools, first-party code packages,
/// and anything installed in the machine home (`plugins/`, and the legacy `notifiers/` and
/// `claim-backends/` trees).
pub fn reserved_ids(home: &Path) -> BTreeMap<String, String> {
    let mut reserved = BTreeMap::new();
    for plugin in hotsheet_plugins::builtin_plugins() {
        reserved.insert(plugin.id().to_string(), "a built-in plugin".to_string());
    }
    for id in FIRST_PARTY_CODE_IDS {
        reserved.insert((*id).to_string(), "a first-party plugin".to_string());
    }
    for tree in ["plugins", "notifiers", "claim-backends"] {
        let root = home.join(tree);
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if is_valid_plugin_id(&name) && entry.path().join(MANIFEST_FILE).exists() {
                reserved
                    .entry(name)
                    .or_insert_with(|| format!("a plugin installed on this machine ({tree}/)"));
            }
        }
    }
    reserved
}

/// The project's package directory, refusing any link out of the project: the
/// `.hotsheet2` and `plugins` directories must be real directories inside `project`.
/// `Ok(None)` when the project has no plugin directory.
pub fn plugins_root(project: &Path) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let project = hotsheet_sync::paths::canonicalize(project)
        .map_err(|e| format!("{}: {e}", project.display()))?;
    let mut current = project.clone();
    for part in [".hotsheet2", "plugins"] {
        current = current.join(part);
        match std::fs::symlink_metadata(&current) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", current.display())),
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "{} is a symbolic link; project plugins must live in the project itself",
                    current.display()
                ));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(format!("{} is not a directory", current.display()));
            }
            Ok(_) => {}
        }
    }
    Ok(Some((project, current)))
}

/// Checks one package directory: a real directory inside the project, holding only real
/// files and directories, with a valid code-bearing manifest whose id is its directory
/// name, is not reserved, and whose program resolves inside the package.
fn load_one(
    project: &Path,
    dir: &Path,
    reserved: &BTreeMap<String, String>,
) -> Result<CodePluginManifest, String> {
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("{e}"))?;
    if meta.file_type().is_symlink() {
        return Err("a symbolic link; a project plugin must be a real directory".into());
    }
    if !meta.is_dir() {
        return Err("not a directory".into());
    }
    let canonical = hotsheet_sync::paths::canonicalize(dir).map_err(|e| format!("{e}"))?;
    if !canonical.starts_with(project) {
        return Err("resolves outside the project".into());
    }
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the directory name is not valid UTF-8")?;
    if let Some(owner) = reserved.get(name) {
        return Err(format!(
            "plugin id {name:?} shadows {owner}; a project plugin never replaces it"
        ));
    }
    validate_package_files(dir).map_err(|e| e.to_string())?;
    let is_data_plugin = std::fs::read_to_string(dir.join(MANIFEST_FILE))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|table| !table.contains_key("executable"));
    if is_data_plugin {
        return Err(
            "an AI-tool data plugin; only code-bearing packages load from a project (HS2-4V38T2)"
                .into(),
        );
    }
    let manifest = CodePluginManifest::load(dir)?;
    let program = manifest.resolve_program(dir)?;
    let program = hotsheet_sync::paths::canonicalize(&program).map_err(|e| format!("{e}"))?;
    if !program.starts_with(&canonical) {
        return Err("the executable resolves outside the plugin directory".into());
    }
    Ok(manifest)
}

/// The code-bearing packages under `<project>/.hotsheet2/plugins`, with every refused
/// directory and why. `home` is the machine's Hot Sheet home, whose installs win.
pub fn discover(project: &Path, home: &Path) -> ProjectDiscovery {
    let mut out = ProjectDiscovery::default();
    let (project, root) = match plugins_root(project) {
        Ok(Some(found)) => found,
        Ok(None) => {
            out.project = hotsheet_sync::paths::canonicalize(project).ok();
            return out;
        }
        Err(reason) => {
            out.project = hotsheet_sync::paths::canonicalize(project).ok();
            out.skipped.push(SkippedProjectPlugin {
                path: project.join(PROJECT_PLUGINS_DIR),
                reason,
            });
            return out;
        }
    };
    out.project = Some(project.clone());
    let reserved = reserved_ids(home);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        // A plain file (a README, say) is not a package.
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_file()) {
            continue;
        }
        if !dir.join(MANIFEST_FILE).exists() && !dir.is_symlink() {
            continue;
        }
        match load_one(&project, &dir, &reserved) {
            Ok(manifest) => out.plugins.push(ProjectPlugin { dir, manifest }),
            Err(reason) => out.skipped.push(SkippedProjectPlugin { path: dir, reason }),
        }
    }
    out
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Approvals {
    schema: u32,
    /// Keyed by the canonical project directory, then the plugin id.
    #[serde(default)]
    projects: BTreeMap<String, BTreeMap<String, crate::trust::Approval>>,
}

/// The machine's approvals of project packages.
#[derive(Clone, Debug)]
pub struct ProjectTrustStore {
    path: PathBuf,
}

fn project_key(project: &Path) -> Result<String, TrustError> {
    let canonical = hotsheet_sync::paths::canonicalize(project)
        .map_err(|e| TrustError::Unreadable(format!("{}: {e}", project.display())))?;
    canonical
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| TrustError::Unreadable("the project path is not valid UTF-8".into()))
}

impl ProjectTrustStore {
    /// The store under `home` (the machine's `HOTSHEET_HOME`).
    pub fn new(home: &Path) -> Self {
        ProjectTrustStore {
            path: home.join(PROJECT_APPROVALS_FILE),
        }
    }

    /// The approvals file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Result<Approvals, TrustError> {
        let unreadable =
            |why: String| TrustError::Unreadable(format!("{}: {why}", self.path.display()));
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                let approvals: Approvals =
                    serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
                if approvals.schema != SCHEMA {
                    return Err(unreadable(format!(
                        "schema {}, expected {SCHEMA}",
                        approvals.schema
                    )));
                }
                Ok(approvals)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Approvals {
                schema: SCHEMA,
                ..Default::default()
            }),
            Err(e) => Err(unreadable(e.to_string())),
        }
    }

    fn write(&self, approvals: &Approvals) -> Result<(), TrustError> {
        let unreadable =
            |e: std::io::Error| TrustError::Unreadable(format!("{}: {e}", self.path.display()));
        let parent = self.path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(unreadable)?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(unreadable)?;
        let bytes = serde_json::to_vec_pretty(approvals)
            .map_err(|e| TrustError::Unreadable(e.to_string()))?;
        file.write_all(&bytes).map_err(unreadable)?;
        files::persist(file, &self.path).map_err(unreadable)?;
        Ok(())
    }

    fn lock(&self) -> Result<FileLock, TrustError> {
        let lock_path = self.path.with_extension("lock");
        let unreadable = |error: std::io::Error| {
            TrustError::Unreadable(format!("{}: {error}", lock_path.display()))
        };
        let parent = self.path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(unreadable)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(unreadable)?;
        FileLock::acquire(file).map_err(unreadable)
    }

    /// The recorded approval of `id` in `project`, if any.
    pub fn approval(
        &self,
        project: &Path,
        id: &str,
    ) -> Result<Option<crate::trust::Approval>, TrustError> {
        let key = project_key(project)?;
        Ok(self
            .read()?
            .projects
            .get(&key)
            .and_then(|ids| ids.get(id))
            .cloned())
    }

    /// Records approval of `project`'s package `id` only if it still has the digest the
    /// person reviewed. A package with links or files outside the project is refused.
    pub fn approve_reviewed(
        &self,
        project: &Path,
        id: &str,
        dir: &Path,
        reviewed: &str,
    ) -> Result<String, TrustError> {
        let key = project_key(project)?;
        validate_package_files(dir).map_err(|e| TrustError::Unreadable(e.to_string()))?;
        let _lock = self.lock()?;
        let digest = TrustStore::digest(dir)?;
        if digest != reviewed {
            return Err(TrustError::Changed {
                id: id.to_string(),
                approved: reviewed.to_string(),
                current: digest,
            });
        }
        let mut approvals = self.read()?;
        approvals.projects.entry(key).or_default().insert(
            id.to_string(),
            crate::trust::Approval {
                digest: digest.clone(),
            },
        );
        self.write(&approvals)?;
        Ok(digest)
    }

    /// Removes the approval of `project`'s package `id`. Returns whether one existed.
    pub fn revoke(&self, project: &Path, id: &str) -> Result<bool, TrustError> {
        let key = project_key(project)?;
        let _lock = self.lock()?;
        let mut approvals = self.read()?;
        let Some(ids) = approvals.projects.get_mut(&key) else {
            return Ok(false);
        };
        let existed = ids.remove(id).is_some();
        if ids.is_empty() {
            approvals.projects.remove(&key);
        }
        if existed {
            self.write(&approvals)?;
        }
        Ok(existed)
    }

    /// Checks that `dir` still matches the approval of `project`'s package `id`, and still
    /// holds only real files. Called before every spawn.
    pub fn check(&self, project: &Path, id: &str, dir: &Path) -> Result<(), TrustError> {
        validate_package_files(dir).map_err(|e| TrustError::Unreadable(e.to_string()))?;
        let current = TrustStore::digest(dir)?;
        match self.approval(project, id)? {
            None => Err(TrustError::NotApproved {
                id: id.to_string(),
                digest: current,
            }),
            Some(approval) if approval.digest == current => Ok(()),
            Some(approval) => Err(TrustError::Changed {
                id: id.to_string(),
                approved: approval.digest,
                current,
            }),
        }
    }

    /// The projects with at least one recorded approval.
    pub fn projects(&self) -> Result<BTreeSet<String>, TrustError> {
        Ok(self.read()?.projects.into_keys().collect())
    }
}

/// `trusted`, `not trusted`, `changed since trusted`, or why trust could not be read.
pub fn trust_state(store: &ProjectTrustStore, project: &Path, id: &str, dir: &Path) -> String {
    match store.check(project, id, dir) {
        Ok(()) => "trusted".to_string(),
        Err(TrustError::NotApproved { .. }) => "not trusted".to_string(),
        Err(TrustError::Changed { .. }) => "changed since trusted".to_string(),
        Err(TrustError::Unreadable(why)) => format!("unknown ({why})"),
    }
}

/// The project consent disclosure and the digest it names, hashed once (HS2-CVX05G).
pub fn review(
    project: &Path,
    plugin: &ProjectPlugin,
    trust: Option<&str>,
) -> Result<(String, String), TrustError> {
    let digest = TrustStore::digest(&plugin.dir)?;
    let disclosure = crate::code_plugin::describe_reviewed(
        &plugin.manifest,
        &plugin.dir,
        trust,
        &digest,
        &provenance(project),
    );
    Ok((disclosure, digest))
}
