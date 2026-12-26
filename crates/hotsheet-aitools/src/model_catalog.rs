//! Optional runtime model-catalog capability for drivable AI tools.
//!
//! The transport advertises the capability through [`Drive::model_catalog`]; callers
//! never branch on a provider id. Runtime model ids and effort levels are authoritative
//! when discovery succeeds, while plugin manifests retain stable labels and provide the
//! complete fallback when discovery is unsupported or unavailable.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use hotsheet_plugins::{AiToolDescriptor, ModelSpec, Plugin};

use crate::catalog_diagnostics::CatalogProbeReport;
use crate::host::drive_for;

/// One model reported by a live provider runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeModelSpec {
    pub id: String,
    pub label: String,
    pub effort_levels: Vec<String>,
    pub default_effort: Option<String>,
    pub is_default: bool,
}

/// The runtime-owned portion of an AI tool's model catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeModelCatalog {
    pub models: Vec<RuntimeModelSpec>,
}

/// Optional live capability exposed by a drive transport.
pub trait RuntimeModelCatalogSource {
    /// Stable runtime version/fingerprint used to invalidate the cache after upgrades.
    /// `cwd` is the probe's private working directory ([`crate::probe::probe_workspace`]).
    fn version(&self, cwd: &Path) -> Result<String, String>;
    /// Query the installed runtime's current catalog, running in `cwd` (HS2-BNDRYP).
    fn discover(&self, cwd: &Path) -> Result<RuntimeModelCatalog, String>;
    /// A fresh, opt-in observation for capabilities with typed probe stages.
    fn diagnostics(&self, _tool: &str, _cwd: &Path) -> Option<CatalogProbeReport> {
        None
    }
}

/// A plugin-declared CLI catalog such as `opencode models` or `agy models`.
#[derive(Debug, Clone)]
pub struct CommandModelCatalog {
    program: String,
    args: Vec<String>,
    effort_levels: Vec<String>,
    default_effort: Option<String>,
    identity_policy: Option<String>,
}

impl CommandModelCatalog {
    pub fn new(
        program: String,
        args: Vec<String>,
        effort_levels: Vec<String>,
        default_effort: Option<String>,
    ) -> Self {
        Self {
            program,
            args,
            effort_levels,
            default_effort,
            identity_policy: None,
        }
    }

    /// Configure a declarative, read-only identity check before any executable probe.
    pub fn with_identity_policy(mut self, policy: Option<String>) -> Self {
        self.identity_policy = policy;
        self
    }

    fn safe_program(&self) -> Result<PathBuf, String> {
        trusted_program(&self.program, self.identity_policy.as_deref())
    }

    fn output(&self, args: &[String], cwd: &Path) -> Result<String, String> {
        let program = self.safe_program()?;
        // HS2-E5B0K0: resolved for the directory it runs in (posix_spawn, no fork).
        let mut command = hotsheet_ticketing::git::launch_resolved(
            &program,
            std::env::var_os("PATH").as_deref(),
            Some(cwd),
        );
        command.args(args).current_dir(cwd);
        // Bounded: a hung tool is killed and the manifest catalog stands in (HS2-BH3M53).
        let output = crate::probe::run_probe(&mut command)?;
        if !output.status.success() {
            return Err(format!(
                "'{} {}' exited with {}",
                self.program,
                args.join(" "),
                output.status
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl RuntimeModelCatalogSource for CommandModelCatalog {
    fn version(&self, cwd: &Path) -> Result<String, String> {
        // A rejected launcher gets its own cache key. A previously accepted CLI must not
        // keep showing its live catalog after PATH changes to an IDE launcher.
        let identity = if self.identity_policy.is_some() {
            let Ok(path) = self.safe_program() else {
                return Ok("unidentified-catalog-executable".into());
            };
            let metadata = std::fs::metadata(&path).map_err(|error| error.to_string())?;
            format!(
                "{}:{}:{:?}:",
                path.display(),
                metadata.len(),
                metadata.modified().ok()
            )
        } else {
            String::new()
        };
        let args = vec!["--version".to_string()];
        let value = self.output(&args, cwd)?.trim().to_string();
        (!value.is_empty())
            .then(|| format!("{identity}{value}"))
            .ok_or_else(|| format!("'{} --version' returned no version", self.program))
    }

    fn discover(&self, cwd: &Path) -> Result<RuntimeModelCatalog, String> {
        let output = self.output(&self.args, cwd)?;
        Ok(
            if self.identity_policy.as_deref() == Some("native-default-install") {
                parse_aligned_catalog(&output, &self.effort_levels, self.default_effort.as_deref())
            } else {
                parse_command_catalog(&output, &self.effort_levels, self.default_effort.as_deref())
            },
        )
    }
}

/// The executable a plugin's read-only command probe may run, under its declared
/// identity policy (`model_catalog_identity`). HS2-JM0GVB: the usage-reset query uses the
/// same check, so an IDE launcher of the same name is never run.
pub fn trusted_program(program: &str, identity_policy: Option<&str>) -> Result<PathBuf, String> {
    match identity_policy {
        None => Ok(PathBuf::from(program)),
        Some("native-default-install") => native_default_install(program),
        Some(policy) => Err(format!(
            "unsupported catalog executable identity policy '{policy}'"
        )),
    }
}

/// The documented installer places a native executable at the default path. A custom
/// directory is trusted only when explicitly set, and still requires a native binary.
/// Otherwise inspect the first PATH match without running it: an IDE script or
/// application symlink is never probed.
fn native_default_install(program: &str) -> Result<PathBuf, String> {
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").ok_or("HOME is unavailable")?;
    #[cfg(windows)]
    let executable_name = if program.to_ascii_lowercase().ends_with(".exe") {
        program.to_string()
    } else {
        format!("{program}.exe")
    };
    #[cfg(not(windows))]
    let executable_name = program.to_string();
    let custom_dir = std::env::var_os("HOTSHEET_ANTIGRAVITY_CLI_DIR").map(PathBuf::from);
    if custom_dir.as_ref().is_some_and(|dir| !dir.is_absolute()) {
        return Err("trusted Antigravity CLI directory must be absolute".into());
    }
    #[cfg(windows)]
    let default = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("LOCALAPPDATA is unavailable")?
        .join("agy/bin/agy.exe");
    #[cfg(not(windows))]
    let default = PathBuf::from(home).join(".local/bin/agy");
    let trusted_custom = custom_dir.is_some();
    let expected = custom_dir
        .map(|dir| dir.join(&executable_name))
        .unwrap_or(default);
    let first = if trusted_custom {
        expected.clone()
    } else if Path::new(program).components().count() > 1 {
        PathBuf::from(program)
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|directory| directory.join(&executable_name))
            .find(|path| path.is_file())
            .ok_or_else(|| format!("{program} is not on PATH"))?
    };
    #[cfg(not(windows))]
    if !trusted_custom && homebrew_cask_wrapper(&first) {
        return Ok(first);
    }
    let metadata = std::fs::symlink_metadata(&first).map_err(|error| error.to_string())?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err("catalog executable is not a regular file".into());
    }
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o111 == 0 {
        return Err("catalog executable is not executable".into());
    }
    if hotsheet_sync::paths::canonicalize(&first).ok()
        != hotsheet_sync::paths::canonicalize(&expected).ok()
        || !expected.is_file()
    {
        return Err("catalog executable is outside the documented CLI install path".into());
    }
    let mut magic = [0u8; 4];
    std::fs::File::open(&first)
        .and_then(|mut file| file.read_exact(&mut magic))
        .map_err(|error| error.to_string())?;
    if !native_magic(magic) {
        return Err("catalog executable is not a native CLI binary".into());
    }
    Ok(first)
}

/// The Homebrew cask that installs the Antigravity agent CLI (HS2-1W3FKC).
#[cfg(not(windows))]
const HOMEBREW_CASK: &str = "antigravity-cli";

/// HS2-1W3FKC: whether `first` (the `agy` on PATH) is the `antigravity-cli` Homebrew cask's
/// command wrapper, read without running anything. Homebrew links `<prefix>/bin/agy` to
/// `<prefix>/Caskroom/antigravity-cli/<version>/.homebrew-command-wrappers/agy`, a two-line
/// shell script that only `exec`s the cask's native `antigravity` binary beside it (with
/// `AGY_CLI_DISABLE_AUTO_UPDATE="true"`, so the Homebrew install is not self-updated).
/// Only that exact layout and script, with a native binary at the named path, passes;
/// the wrapper itself is then probed, so the cask's environment applies. An IDE launcher,
/// any other script, or another cask keeps the bundled catalog.
#[cfg(not(windows))]
fn homebrew_cask_wrapper(first: &Path) -> bool {
    let is_link =
        std::fs::symlink_metadata(first).is_ok_and(|metadata| metadata.file_type().is_symlink());
    let Some(wrapper) = is_link
        .then(|| hotsheet_sync::paths::canonicalize(first).ok())
        .flatten()
    else {
        return false;
    };
    let name = |path: Option<&Path>| {
        path.and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .map(str::to_owned)
    };
    let wrappers = wrapper.parent();
    let version = wrappers.and_then(Path::parent);
    let cask = version.and_then(Path::parent);
    let laid_out = name(Some(&wrapper)).as_deref() == Some("agy")
        && name(wrappers).as_deref() == Some(".homebrew-command-wrappers")
        && name(cask).as_deref() == Some(HOMEBREW_CASK)
        && name(cask.and_then(Path::parent)).as_deref() == Some("Caskroom");
    let Some(version) = version.filter(|_| laid_out) else {
        return false;
    };
    let native = version.join("antigravity");
    let metadata = std::fs::symlink_metadata(&wrapper);
    if !metadata.is_ok_and(|metadata| metadata.is_file() && metadata.len() <= 4096) {
        return false;
    }
    let Ok(script) = std::fs::read_to_string(&wrapper) else {
        return false;
    };
    let mut lines = script.lines().filter(|line| !line.trim().is_empty());
    let shebang = lines.next().map(str::trim);
    let exec: Vec<&str> = lines
        .next()
        .map(|line| line.split_whitespace().collect())
        .unwrap_or_default();
    let command = match exec.as_slice() {
        ["AGY_CLI_DISABLE_AUTO_UPDATE=\"true\"", rest @ ..] | rest => rest,
    };
    // The script names the native binary beside it, by any spelling of that path.
    let names_native = match command {
        ["exec", target, "\"$@\""] => target
            .strip_prefix('"')
            .and_then(|target| target.strip_suffix('"'))
            .and_then(|target| hotsheet_sync::paths::canonicalize(Path::new(target)).ok())
            .is_some_and(|target| target == native),
        _ => false,
    };
    matches!(shebang, Some("#!/bin/bash" | "#!/bin/sh"))
        && lines.next().is_none()
        && names_native
        && native_executable(&native)
}

/// A regular (not linked), executable file that starts with a native binary header.
#[cfg(not(windows))]
fn native_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.file_type().is_file()
        || std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o111 == 0
    {
        return false;
    }
    let mut magic = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok_and(|()| native_magic(magic))
}

/// The first four bytes of an ELF, PE or Mach-O (thin or universal) executable.
fn native_magic(magic: [u8; 4]) -> bool {
    magic == *b"\x7fELF"
        || magic[..2] == *b"MZ"
        || matches!(
            magic,
            [0xcf, 0xfa, 0xed, 0xfe]
                | [0xfe, 0xed, 0xfa, 0xcf]
                | [0xca, 0xfe, 0xba, 0xbe]
                | [0xbe, 0xba, 0xfe, 0xca]
        )
}

/// Antigravity CLI prints an id followed by at least two spaces (or a tab) and a label.
/// Reject other text so an unsupported output never becomes a bogus model id.
fn parse_aligned_catalog(
    output: &str,
    effort_levels: &[String],
    default_effort: Option<&str>,
) -> RuntimeModelCatalog {
    let rows = output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let offset = line.find('\t').or_else(|| line.find("  "))?;
            let (id, label) = line.split_at(offset);
            let id = id.trim();
            let label = label.trim();
            (!id.is_empty() && !id.contains(char::is_whitespace) && !label.is_empty())
                .then(|| format!("{id}\t{label}"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    parse_command_catalog(&rows, effort_levels, default_effort)
}

fn parse_command_catalog(
    output: &str,
    effort_levels: &[String],
    default_effort: Option<&str>,
) -> RuntimeModelCatalog {
    RuntimeModelCatalog {
        models: output
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() {
                    return None;
                }
                let (id, label) = line
                    .split_once('\t')
                    .map_or((line, line), |(id, label)| (id.trim(), label.trim()));
                (!id.is_empty()).then(|| RuntimeModelSpec {
                    id: id.to_string(),
                    label: if label.is_empty() { id } else { label }.to_string(),
                    effort_levels: effort_levels.to_vec(),
                    default_effort: default_effort.map(str::to_string),
                    is_default: false,
                })
            })
            .collect(),
    }
}

#[derive(Debug, Clone)]
struct CachedCatalog {
    version: String,
    catalog: Option<RuntimeModelCatalog>,
}

/// Per-process cache. A failed lookup is cached for its runtime version as well, so an
/// unavailable provider cannot turn client refreshes into repeated process launches.
#[derive(Debug, Default)]
pub struct ModelCatalogCache {
    entries: HashMap<String, CachedCatalog>,
}

impl ModelCatalogCache {
    /// Resolve one manifest descriptor through an optional runtime capability.
    pub fn resolve(
        &mut self,
        manifest: AiToolDescriptor,
        source: Option<&dyn RuntimeModelCatalogSource>,
        cwd: &Path,
        refresh: bool,
    ) -> AiToolDescriptor {
        let Some(source) = source else {
            return manifest;
        };
        let Some(version) = source
            .version(cwd)
            .ok()
            .filter(|value| !value.trim().is_empty())
        else {
            return self
                .entries
                .get(&manifest.id)
                .and_then(|entry| entry.catalog.as_ref())
                .map_or(manifest.clone(), |catalog| {
                    merge_runtime_catalog(manifest, catalog)
                });
        };
        let existing = self.entries.get(&manifest.id).cloned();
        if !refresh
            && existing
                .as_ref()
                .is_some_and(|entry| entry.version == version)
        {
            return existing
                .and_then(|entry| entry.catalog)
                .map_or(manifest.clone(), |catalog| {
                    merge_runtime_catalog(manifest, &catalog)
                });
        }

        match source.discover(cwd) {
            Ok(catalog) if !catalog.models.is_empty() => {
                self.entries.insert(
                    manifest.id.clone(),
                    CachedCatalog {
                        version,
                        catalog: Some(catalog.clone()),
                    },
                );
                merge_runtime_catalog(manifest, &catalog)
            }
            _ if existing
                .as_ref()
                .is_some_and(|entry| entry.version == version && entry.catalog.is_some()) =>
            {
                merge_runtime_catalog(manifest, existing.unwrap().catalog.as_ref().unwrap())
            }
            _ => {
                self.entries.insert(
                    manifest.id.clone(),
                    CachedCatalog {
                        version,
                        catalog: None,
                    },
                );
                manifest
            }
        }
    }
}

/// The environment switch that keeps discovery from executing installed tools.
pub const AI_TOOL_PROBES_ENV: &str = "HOTSHEET_AI_TOOL_PROBES";

/// Whether discovery may run installed tools' version and model-catalog commands.
/// `HOTSHEET_AI_TOOL_PROBES=off` keeps every provider on its bundled offline catalog
/// without executing anything. `.cargo/config.toml` forces it for every test process so
/// no test runs the developer's real AI tools or their network calls (HS2-7W3D7V).
pub fn ai_tool_probes_enabled() -> bool {
    std::env::var_os(AI_TOOL_PROBES_ENV).is_none_or(|value| value != "off")
}

/// Discover all installed drivable plugins, enriching only those whose drive exposes a
/// runtime catalog capability. Registry order remains stable.
///
/// Every probe runs in one fresh private directory for this scan, never in a ticket
/// store or the caller's directory (HS2-BNDRYP, [`crate::probe::probe_workspace`]).
/// When that directory cannot be made, no tool runs and the bundled catalogs stand in.
pub fn discover_ai_tool_descriptors(
    search_dirs: &[PathBuf],
    cache: &mut ModelCatalogCache,
    refresh: bool,
) -> Vec<AiToolDescriptor> {
    let workspace = ai_tool_probes_enabled()
        .then(crate::probe::probe_workspace)
        .and_then(Result::ok);
    let cwd = workspace.as_ref().map(tempfile::TempDir::path);
    hotsheet_plugins::detected_drivable_plugins(search_dirs)
        .into_iter()
        .filter_map(|plugin| resolve_plugin(&plugin, cwd, cache, refresh))
        .collect()
}

/// `cwd` is the scan's probe workspace; `None` means no tool may run.
fn resolve_plugin(
    plugin: &Plugin,
    cwd: Option<&Path>,
    cache: &mut ModelCatalogCache,
    refresh: bool,
) -> Option<AiToolDescriptor> {
    let manifest = hotsheet_plugins::ai_tool_descriptor(plugin)?;
    let Some(cwd) = cwd else {
        return Some(cache.resolve(manifest, None, Path::new("."), refresh));
    };
    let drive = drive_for(plugin);
    Some(
        cache.resolve(
            manifest,
            drive
                .as_deref()
                .and_then(crate::drive::Drive::model_catalog),
            cwd,
            refresh,
        ),
    )
}

fn merge_runtime_catalog(
    mut descriptor: AiToolDescriptor,
    runtime: &RuntimeModelCatalog,
) -> AiToolDescriptor {
    let declared = descriptor
        .models
        .iter()
        .map(|model| (model.id.as_str(), model))
        .collect::<HashMap<_, _>>();
    let mut seen = HashSet::new();
    let models = runtime
        .models
        .iter()
        .filter(|model| !model.id.trim().is_empty() && seen.insert(model.id.as_str()))
        .map(|model| {
            let fallback = declared.get(model.id.as_str());
            ModelSpec {
                id: model.id.clone(),
                label: fallback
                    .map(|model| model.label.clone())
                    .filter(|label| !label.trim().is_empty())
                    .or_else(|| (!model.label.trim().is_empty()).then(|| model.label.clone()))
                    .unwrap_or_else(|| model.id.clone()),
                effort_levels: model.effort_levels.clone(),
            }
        })
        .collect::<Vec<_>>();
    if models.is_empty() {
        return descriptor;
    }

    let runtime_default = runtime
        .models
        .iter()
        .find(|model| model.is_default && models.iter().any(|item| item.id == model.id));
    let default_model = runtime_default
        .map(|model| model.id.clone())
        .or_else(|| {
            descriptor
                .default_model
                .clone()
                .filter(|id| models.iter().any(|model| &model.id == id))
        })
        .or_else(|| models.first().map(|model| model.id.clone()));
    let default_effort = default_model
        .as_deref()
        .and_then(|id| runtime.models.iter().find(|model| model.id == id))
        .and_then(|model| model.default_effort.clone())
        .filter(|effort| {
            models
                .iter()
                .find(|model| Some(model.id.as_str()) == default_model.as_deref())
                .is_some_and(|model| model.effort_levels.contains(effort))
        })
        .or_else(|| {
            descriptor.default_effort.clone().filter(|effort| {
                models
                    .iter()
                    .find(|model| Some(model.id.as_str()) == default_model.as_deref())
                    .is_some_and(|model| model.effort_levels.contains(effort))
            })
        });
    descriptor.models = models;
    descriptor.default_model = default_model;
    descriptor.default_effort = default_effort;
    descriptor
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    struct FakeCatalog {
        version: RefCell<Result<String, String>>,
        catalog: RefCell<Result<RuntimeModelCatalog, String>>,
        calls: Cell<usize>,
    }

    impl RuntimeModelCatalogSource for FakeCatalog {
        fn version(&self, _cwd: &Path) -> Result<String, String> {
            self.version.borrow().clone()
        }

        fn discover(&self, _cwd: &Path) -> Result<RuntimeModelCatalog, String> {
            self.calls.set(self.calls.get() + 1);
            self.catalog.borrow().clone()
        }
    }

    fn descriptor() -> AiToolDescriptor {
        AiToolDescriptor {
            id: "example".into(),
            display_name: "Example".into(),
            models: vec![
                ModelSpec {
                    id: "stable".into(),
                    label: "Stable label".into(),
                    effort_levels: vec!["low".into()],
                },
                ModelSpec {
                    id: "fallback".into(),
                    label: "Fallback".into(),
                    effort_levels: vec!["medium".into()],
                },
            ],
            default_model: Some("fallback".into()),
            default_effort: Some("medium".into()),
            actions: vec!["change_model".into()],
            ..AiToolDescriptor::default()
        }
    }

    #[test]
    fn command_catalog_accepts_id_only_and_tab_labeled_runtime_rows() {
        let catalog = parse_command_catalog(
            "provider/first\nprovider/second\tSecond model\n\n",
            &["low".into(), "high".into()],
            Some("high"),
        );
        assert_eq!(
            catalog
                .models
                .iter()
                .map(|model| (model.id.as_str(), model.label.as_str()))
                .collect::<Vec<_>>(),
            [
                ("provider/first", "provider/first"),
                ("provider/second", "Second model"),
            ]
        );
        assert_eq!(catalog.models[0].effort_levels, ["low", "high"]);
        assert_eq!(catalog.models[0].default_effort.as_deref(), Some("high"));
    }

    #[test]
    fn aligned_catalog_accepts_documented_cli_columns_and_ignores_other_text() {
        let catalog = parse_aligned_catalog(
            "gemini-3.8-flash-high     Gemini 3.8 Flash (High)\nunsupported catalog\ngemini-3.8-flash-medium\tGemini 3.8 Flash (Medium)\n",
            &["low".into(), "high".into()],
            Some("high"),
        );
        assert_eq!(catalog.models.len(), 2);
        assert_eq!(catalog.models[0].id, "gemini-3.8-flash-high");
        assert_eq!(catalog.models[0].label, "Gemini 3.8 Flash (High)");
        assert_eq!(catalog.models[1].id, "gemini-3.8-flash-medium");
    }

    fn catalog(model: &str, default: bool) -> RuntimeModelCatalog {
        RuntimeModelCatalog {
            models: vec![RuntimeModelSpec {
                id: model.into(),
                label: format!("Runtime {model}"),
                effort_levels: vec!["high".into()],
                default_effort: Some("high".into()),
                is_default: default,
            }],
        }
    }

    #[test]
    fn runtime_ids_and_efforts_merge_with_manifest_labels_and_defaults() {
        let source = FakeCatalog {
            version: RefCell::new(Ok("1".into())),
            catalog: RefCell::new(Ok(RuntimeModelCatalog {
                models: vec![
                    RuntimeModelSpec {
                        id: "stable".into(),
                        label: "Runtime Stable".into(),
                        effort_levels: vec!["medium".into(), "high".into()],
                        default_effort: Some("high".into()),
                        is_default: false,
                    },
                    RuntimeModelSpec {
                        id: "new".into(),
                        label: "New model".into(),
                        effort_levels: vec!["low".into()],
                        default_effort: Some("low".into()),
                        is_default: true,
                    },
                    RuntimeModelSpec {
                        id: "fallback".into(),
                        label: "Runtime Fallback".into(),
                        effort_levels: Vec::new(),
                        default_effort: None,
                        is_default: false,
                    },
                ],
            })),
            calls: Cell::new(0),
        };
        let resolved = ModelCatalogCache::default().resolve(
            descriptor(),
            Some(&source),
            Path::new("/work"),
            false,
        );
        assert_eq!(
            resolved
                .models
                .iter()
                .map(|model| {
                    (
                        model.id.clone(),
                        model.label.clone(),
                        model.effort_levels.clone(),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                (
                    "stable".to_string(),
                    "Stable label".to_string(),
                    vec!["medium".to_string(), "high".to_string()]
                ),
                (
                    "new".to_string(),
                    "New model".to_string(),
                    vec!["low".to_string()]
                ),
                (
                    "fallback".to_string(),
                    "Fallback".to_string(),
                    Vec::<String>::new()
                )
            ]
        );
        assert_eq!(resolved.default_model.as_deref(), Some("new"));
        assert_eq!(resolved.default_effort.as_deref(), Some("low"));
        assert_eq!(resolved.actions, ["change_model"]);
    }

    #[test]
    fn cache_reuses_a_version_and_invalidates_when_the_runtime_changes() {
        let source = FakeCatalog {
            version: RefCell::new(Ok("1".into())),
            catalog: RefCell::new(Ok(catalog("stable", true))),
            calls: Cell::new(0),
        };
        let mut cache = ModelCatalogCache::default();
        assert_eq!(
            cache
                .resolve(descriptor(), Some(&source), Path::new("/work"), false)
                .models[0]
                .id,
            "stable"
        );
        *source.catalog.borrow_mut() = Ok(catalog("new", true));
        assert_eq!(
            cache
                .resolve(descriptor(), Some(&source), Path::new("/work"), false)
                .models[0]
                .id,
            "stable",
            "same-version reads use the cache"
        );
        assert_eq!(source.calls.get(), 1);

        *source.version.borrow_mut() = Ok("2".into());
        assert_eq!(
            cache
                .resolve(descriptor(), Some(&source), Path::new("/work"), false)
                .models[0]
                .id,
            "new"
        );
        assert_eq!(source.calls.get(), 2);
    }

    #[test]
    fn errors_fall_back_without_retrying_until_forced_or_version_changes() {
        let source = FakeCatalog {
            version: RefCell::new(Ok("1".into())),
            catalog: RefCell::new(Err("offline".into())),
            calls: Cell::new(0),
        };
        let mut cache = ModelCatalogCache::default();
        for _ in 0..2 {
            assert_eq!(
                cache
                    .resolve(descriptor(), Some(&source), Path::new("/work"), false)
                    .models[0]
                    .id,
                "stable"
            );
        }
        assert_eq!(source.calls.get(), 1, "same-version failure is cached");
        *source.catalog.borrow_mut() = Ok(catalog("new", true));
        assert_eq!(
            cache
                .resolve(descriptor(), Some(&source), Path::new("/work"), true)
                .models[0]
                .id,
            "new",
            "an explicit client refresh retries"
        );
        assert_eq!(source.calls.get(), 2);

        *source.catalog.borrow_mut() = Err("transient refresh failure".into());
        assert_eq!(
            cache
                .resolve(descriptor(), Some(&source), Path::new("/work"), true)
                .models[0]
                .id,
            "new",
            "a failed forced refresh retains the same-version last-good catalog"
        );
        assert_eq!(source.calls.get(), 3);

        *source.version.borrow_mut() = Err("version unavailable".into());
        assert_eq!(
            cache
                .resolve(descriptor(), Some(&source), Path::new("/work"), true)
                .models[0]
                .id,
            "new",
            "a transient version-probe error retains the last good catalog"
        );
        assert_eq!(source.calls.get(), 3);
    }

    #[test]
    fn a_failed_new_runtime_version_does_not_reuse_the_old_catalog() {
        let source = FakeCatalog {
            version: RefCell::new(Ok("1".into())),
            catalog: RefCell::new(Ok(catalog("runtime-only", true))),
            calls: Cell::new(0),
        };
        let mut cache = ModelCatalogCache::default();
        assert_eq!(
            cache
                .resolve(descriptor(), Some(&source), Path::new("/work"), false)
                .models[0]
                .id,
            "runtime-only"
        );

        *source.version.borrow_mut() = Ok("2".into());
        *source.catalog.borrow_mut() = Err("upgraded runtime is unavailable".into());
        let fallback = cache.resolve(descriptor(), Some(&source), Path::new("/work"), false);
        assert_eq!(
            fallback
                .models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            ["stable", "fallback"],
            "an old runtime catalog must not survive a version change"
        );
        cache.resolve(descriptor(), Some(&source), Path::new("/work"), false);
        assert_eq!(source.calls.get(), 2, "the new-version failure is cached");

        *source.version.borrow_mut() = Ok("3".into());
        *source.catalog.borrow_mut() = Ok(catalog("recovered", true));
        assert_eq!(
            cache
                .resolve(descriptor(), Some(&source), Path::new("/work"), false)
                .models[0]
                .id,
            "recovered"
        );
        assert_eq!(source.calls.get(), 3);
    }
}
