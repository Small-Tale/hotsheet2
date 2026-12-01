//! Machine-local aliases for native provider credential directories (HS2-AA5F0F).
//! The registry uses directory metadata only. Authentication stays with the provider.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use hotsheet_model::Ulid;
use hotsheet_sync::{
    env_path::{default_codex_home, env_path},
    paths::canonicalize,
};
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

impl FromStr for NativeAuthProvider {
    type Err = ProfileRegistryError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "codex" => Ok(Self::Codex),
            "claude" => Ok(Self::Claude),
            _ => Err(ProfileRegistryError::UnsupportedProvider),
        }
    }
}

#[derive(Default)]
pub struct NativeAuthDefaults {
    pub codex: Option<PathBuf>,
    pub claude: Option<PathBuf>,
}

impl NativeAuthDefaults {
    pub fn from_environment() -> Self {
        let home = if cfg!(windows) {
            env_path("USERPROFILE").or_else(|| env_path("HOME"))
        } else {
            env_path("HOME")
        };
        Self {
            codex: Some(default_codex_home()),
            claude: env_path("CLAUDE_CONFIG_DIR")
                .or_else(|| home.as_ref().map(|home| home.join(".claude"))),
        }
    }

    fn contains(
        &self,
        provider: NativeAuthProvider,
        directory: &Path,
        identity: DirectoryIdentity,
    ) -> bool {
        let default = match provider {
            NativeAuthProvider::Codex => self.codex.as_deref(),
            NativeAuthProvider::Claude => self.claude.as_deref(),
        }
        .and_then(|path| {
            // The launcher joins credential filenames to an explicit empty CODEX_HOME.
            // Those files resolve in the working directory.
            let path = if path.as_os_str().is_empty() {
                Path::new(".")
            } else {
                path
            };
            existing_directory(path)
        });
        default.is_some_and(|default| {
            default == directory || DirectoryIdentity::read(&default) == Some(identity)
        })
    }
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
            && !defaults.contains(self.provider, &self.directory, self.identity)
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
        if self.defaults.contains(provider, &directory, identity) {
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
