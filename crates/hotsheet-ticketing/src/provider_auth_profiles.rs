//! Machine-local aliases for native provider credential directories (HS2-AA5F0F).
//! The registry uses directory metadata only. Authentication stays with the provider.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use hotsheet_model::Ulid;
use hotsheet_sync::paths::canonicalize;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::file_lock::FileLock;
use crate::orchestration::valid_identifier;
use crate::store::write_file_atomically;

mod directory_identity;
use directory_identity::DirectoryIdentity;

const VERSION: u32 = 1;
const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeAuthProvider {
    Codex,
    Claude,
}

/// Ambient defaults supplied by the built-in tool plugins (HS2-6HQ3TJ).
pub type NativeAuthDefaults = BTreeMap<NativeAuthProvider, PathBuf>;

/// The configured aliases and their currently resolvable native contexts.
pub type ResolvedNativeAuthBindings =
    BTreeMap<(NativeAuthProvider, String), Option<ResolvedNativeAuthProfile>>;

fn is_default_directory(
    defaults: &NativeAuthDefaults,
    provider: NativeAuthProvider,
    directory: &Path,
    identity: DirectoryIdentity,
) -> bool {
    let default = defaults.get(&provider).and_then(|path| {
        // An explicitly empty default resolves relative to the working directory.
        let path = if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path.as_path()
        };
        existing_directory(path)
    });
    default.is_some_and(|default| {
        default == directory || DirectoryIdentity::read(&default) == Some(identity)
    })
}

/// The internal context chosen for a provider read. The generation fences results
/// arriving after the alias has been unbound or rebound. Never serialize this type.
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedNativeAuthProfile {
    pub directory: PathBuf,
    pub generation: Ulid,
}

/// A registry entry safe to display. Directory availability says whether the stored
/// directory can be selected. The native integration establishes authentication separately.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct NativeAuthProfileStatus {
    pub provider: NativeAuthProvider,
    pub alias: String,
    pub directory_available: bool,
}

#[derive(Debug, Error)]
pub enum ProfileRegistryError {
    #[error("choose native auth provider codex or claude")]
    UnsupportedProvider,
    #[error(
        "use a bounded local alias with ASCII letters, digits, dots, dashes or underscores, other than default"
    )]
    InvalidAlias,
    #[error("an absolute path to an existing native profile directory is required")]
    InvalidDirectory,
    #[error("a stable filesystem identity is required for the native profile directory")]
    UnverifiableDirectory,
    #[error("this directory is the provider's default native context")]
    DefaultDirectory,
    #[error("this native directory is already bound for the provider")]
    DirectoryInUse,
    #[error("the native profile registry contains invalid data")]
    InvalidRegistry,
    #[error("the native profile registry exceeds its size limit")]
    RegistryTooLarge,
    #[error("native profile registry I/O failed: {0}")]
    Io(#[from] io::Error),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryFile {
    version: u32,
    bindings: Vec<Binding>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    provider: NativeAuthProvider,
    alias: String,
    directory: PathBuf,
    identity: DirectoryIdentity,
    generation: Ulid,
}

impl Binding {
    fn available(&self, defaults: &NativeAuthDefaults) -> bool {
        existing_directory(&self.directory).as_ref() == Some(&self.directory)
            && DirectoryIdentity::read(&self.directory) == Some(self.identity)
            && !is_default_directory(defaults, self.provider, &self.directory, self.identity)
    }
}

pub struct NativeAuthProfileRegistry {
    path: PathBuf,
    defaults: NativeAuthDefaults,
}

impl NativeAuthProfileRegistry {
    pub fn new(machine_home: &Path, defaults: NativeAuthDefaults) -> Self {
        Self {
            path: machine_home.join("native-auth-profiles.json"),
            defaults,
        }
    }

    pub fn register(
        &self,
        provider: NativeAuthProvider,
        alias: &str,
        directory: &Path,
    ) -> Result<NativeAuthProfileStatus, ProfileRegistryError> {
        validate_alias(alias)?;
        if !directory.is_absolute() {
            return Err(ProfileRegistryError::InvalidDirectory);
        }
        let _lock = self.lock()?;
        let directory =
            existing_directory(directory).ok_or(ProfileRegistryError::InvalidDirectory)?;
        let identity = DirectoryIdentity::read(&directory)
            .ok_or(ProfileRegistryError::UnverifiableDirectory)?;
        if is_default_directory(&self.defaults, provider, &directory, identity) {
            return Err(ProfileRegistryError::DefaultDirectory);
        }
        let mut bindings = self.read()?;
        if bindings.iter().any(|binding| {
            binding.provider == provider
                && binding.alias != alias
                && (binding.directory == directory || binding.identity == identity)
        }) {
            return Err(ProfileRegistryError::DirectoryInUse);
        }
        let matches_alias =
            |binding: &Binding| binding.provider == provider && binding.alias == alias;
        if !bindings.iter().any(|binding| {
            matches_alias(binding) && binding.directory == directory && binding.identity == identity
        }) {
            bindings.retain(|binding| !matches_alias(binding));
            bindings.push(Binding {
                provider,
                alias: alias.into(),
                directory,
                identity,
                generation: Ulid::new(),
            });
            bindings.sort_by(|a, b| (a.provider, &a.alias).cmp(&(b.provider, &b.alias)));
            self.write(bindings)?;
        }
        Ok(NativeAuthProfileStatus {
            provider,
            alias: alias.into(),
            directory_available: true,
        })
    }

    pub fn list(&self) -> Result<Vec<NativeAuthProfileStatus>, ProfileRegistryError> {
        Ok(self
            .read()?
            .into_iter()
            .map(|binding| NativeAuthProfileStatus {
                provider: binding.provider,
                directory_available: binding.available(&self.defaults),
                alias: binding.alias,
            })
            .collect())
    }

    /// A single registry read supplies every explicit alias and its verified generation.
    /// An unavailable directory keeps its alias but supplies no context. These contexts
    /// remain internal to the native observer; only the aliases may enter a host snapshot.
    pub fn resolved_bindings(&self) -> Result<ResolvedNativeAuthBindings, ProfileRegistryError> {
        Ok(self
            .read()?
            .into_iter()
            .map(|binding| {
                let resolved =
                    binding
                        .available(&self.defaults)
                        .then_some(ResolvedNativeAuthProfile {
                            directory: binding.directory,
                            generation: binding.generation,
                        });
                ((binding.provider, binding.alias), resolved)
            })
            .collect())
    }

    /// Resolve only the exact configured alias. An unbound alias, missing or changed
    /// directory, or a directory now used as the provider default resolves to none.
    pub fn resolve(
        &self,
        provider: NativeAuthProvider,
        alias: &str,
    ) -> Result<Option<ResolvedNativeAuthProfile>, ProfileRegistryError> {
        validate_alias(alias)?;
        Ok(self
            .read()?
            .into_iter()
            .find(|binding| binding.provider == provider && binding.alias == alias)
            .filter(|binding| binding.available(&self.defaults))
            .map(|binding| ResolvedNativeAuthProfile {
                directory: binding.directory,
                generation: binding.generation,
            }))
    }

    pub fn unbind(
        &self,
        provider: NativeAuthProvider,
        alias: &str,
    ) -> Result<bool, ProfileRegistryError> {
        validate_alias(alias)?;
        let _lock = self.lock()?;
        let mut bindings = self.read()?;
        let before = bindings.len();
        bindings.retain(|binding| binding.provider != provider || binding.alias != alias);
        let removed = bindings.len() != before;
        if removed {
            self.write(bindings)?;
        }
        Ok(removed)
    }

    fn lock(&self) -> io::Result<FileLock> {
        fs::create_dir_all(self.path.parent().expect("registry path in machine home"))?;
        FileLock::acquire(
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(self.path.with_extension("lock"))?,
        )
    }

    fn read(&self) -> Result<Vec<Binding>, ProfileRegistryError> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(ProfileRegistryError::RegistryTooLarge);
        }
        let record: RegistryFile =
            serde_json::from_slice(&bytes).map_err(|_| ProfileRegistryError::InvalidRegistry)?;
        if record.version != VERSION {
            return Err(ProfileRegistryError::InvalidRegistry);
        }
        let mut aliases = BTreeSet::new();
        let mut directories = BTreeSet::new();
        let mut identities = BTreeSet::new();
        for binding in &record.bindings {
            if validate_alias(&binding.alias).is_err()
                || !binding.directory.is_absolute()
                || !aliases.insert((binding.provider, &binding.alias))
                || !directories.insert((binding.provider, &binding.directory))
                || !identities.insert((binding.provider, binding.identity))
            {
                return Err(ProfileRegistryError::InvalidRegistry);
            }
        }
        Ok(record.bindings)
    }

    fn write(&self, bindings: Vec<Binding>) -> Result<(), ProfileRegistryError> {
        let mut bytes = serde_json::to_vec_pretty(&RegistryFile {
            version: VERSION,
            bindings,
        })
        .map_err(|_| ProfileRegistryError::InvalidRegistry)?;
        bytes.push(b'\n');
        if bytes.len() > MAX_BYTES {
            return Err(ProfileRegistryError::RegistryTooLarge);
        }
        Ok(write_file_atomically(&self.path, &bytes)?)
    }
}

fn existing_directory(path: &Path) -> Option<PathBuf> {
    let directory = canonicalize(path).ok()?;
    directory.is_dir().then_some(directory)
}

fn validate_alias(alias: &str) -> Result<(), ProfileRegistryError> {
    if alias.eq_ignore_ascii_case("default") || valid_identifier(alias).is_err() {
        return Err(ProfileRegistryError::InvalidAlias);
    }
    Ok(())
}

#[cfg(test)]
#[path = "provider_auth_profiles_tests.rs"]
mod tests;
