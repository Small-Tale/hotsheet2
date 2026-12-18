//! Durable, content-keyed hook CLI installations under the machine home (HS2-0VVX4W).
//!
//! Generated AI-tool hooks name an absolute `hotsheet-cli`. An open session keeps that command
//! until it restarts, so the binary must outlive the build profile or install that ran setup.
//! Headless setup publishes the running CLI here, and every setup writer (CLI, server refresh,
//! the desktop host's server) selects the same artifact for the same bytes.
//!
//! Layout: `HOTSHEET_HOME/bin/hook-cli-v1/<raw sha256>/hotsheet-cli[.exe]` plus `receipt.json`.
//! An entry is immutable once published: an unchanged CLI reuses it without writing, a changed
//! CLI gets a new entry, and older entries stay because live sessions may still name them. A
//! broken entry is moved aside (never deleted) and republished. The desktop host's legacy
//! `bin/hotsheet-cli` file is a different path and is never touched here.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The versioned namespace directory under `HOTSHEET_HOME/bin`.
pub const NAMESPACE: &str = "hook-cli-v1";
const RECEIPT: &str = "receipt.json";
const LOCK: &str = ".publish.lock";
const RECEIPT_SCHEMA: u32 = 1;

/// The recovery a failed publication names. The previous hook command stays in place.
pub const RECOVERY: &str = "the previous hook command was left unchanged; fix the cause and \
rerun `hotsheet-cli setup --refresh`, or set HOTSHEET_HOOK_CLI_BIN to an absolute, already \
installed hotsheet-cli";

/// What [`publish`] did to provide the returned executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// An intact entry for these bytes already existed; nothing was written.
    Reused,
    /// A new entry was published.
    Installed,
    /// A broken entry was moved aside to `quarantined` and a fresh one published.
    Recovered { quarantined: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub path: PathBuf,
    pub outcome: Outcome,
}

#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    #[error("cannot read hook CLI source {path}: {source}")]
    Source { path: PathBuf, source: io::Error },
    #[error("refusing to publish the hook CLI through symlinked path {0}")]
    Symlink(PathBuf),
    #[error("hook CLI source {0} changed while it was being copied")]
    SourceChanged(PathBuf),
    #[error("cannot publish the hook CLI under {dir}: {source}; {recovery}", recovery = RECOVERY)]
    Io { dir: PathBuf, source: io::Error },
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Receipt {
    schema: u32,
    source_sha256: String,
    installed_sha256: String,
    size: u64,
}

/// The namespace directory for `home`.
pub fn namespace(home: &Path) -> PathBuf {
    home.join("bin").join(NAMESPACE)
}

fn executable_name() -> String {
    format!("hotsheet-cli{}", std::env::consts::EXE_SUFFIX)
}

/// The executable path an entry for `digest` uses.
pub fn entry_executable(home: &Path, digest: &str) -> PathBuf {
    namespace(home).join(digest).join(executable_name())
}

/// The installed executable for `source`'s exact bytes, when an intact entry exists. Read-only:
/// it creates, locks and repairs nothing, so diagnosis and render-only refreshes can call it.
pub fn find(home: &Path, source: &Path) -> Option<PathBuf> {
    let digest = file_digest(source).ok()?;
    if symlinked_component(home).is_some() {
        return None;
    }
    let dir = namespace(home).join(&digest);
    matches!(inspect(&dir, &digest), Entry::Intact).then(|| dir.join(executable_name()))
}

/// Publish `source` (an absolute `hotsheet-cli`) into the namespace, or reuse its intact entry.
pub fn publish(home: &Path, source: &Path) -> Result<Published, PublishError> {
    publish_with(home, source, |_| Ok(()))
}

/// [`publish`] with a hook that runs on the complete staged directory just before it is moved
/// into place. Tests inject stage failures through it.
pub(crate) fn publish_with(
    home: &Path,
    source: &Path,
    before_promote: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<Published, PublishError> {
    let digest = file_digest(source).map_err(|error| PublishError::Source {
        path: source.to_path_buf(),
        source: error,
    })?;
    if let Some(link) = symlinked_component(home) {
        return Err(PublishError::Symlink(link));
    }
    let ns = namespace(home);
    let io_error = |source: io::Error| PublishError::Io {
        dir: ns.clone(),
        source,
    };
    fs::create_dir_all(&ns).map_err(io_error)?;
    // Re-check after creation so a link raced into place is not followed.
    if let Some(link) = symlinked_component(home) {
        return Err(PublishError::Symlink(link));
    }
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(ns.join(LOCK))
        .map_err(io_error)?;
    let _lock = hotsheet_ticketing::FileLock::acquire(lock_file).map_err(io_error)?;

    let dir = ns.join(&digest);
    let mut quarantined = None;
    match inspect(&dir, &digest) {
        Entry::Intact => {
            return Ok(Published {
                path: dir.join(executable_name()),
                outcome: Outcome::Reused,
            });
        }
        Entry::Symlink => return Err(PublishError::Symlink(dir)),
        Entry::Absent => {}
        Entry::Broken => {
            let aside = ns.join(format!(".broken-{digest}-{}", unique_suffix()));
            fs::rename(&dir, &aside).map_err(io_error)?;
            quarantined = Some(aside);
        }
    }

    let stage = ns.join(format!(".stage-{}", unique_suffix()));
    let result = stage_entry(&stage, source, &digest)
        .and_then(|()| before_promote(&stage).map_err(io_error))
        .and_then(|()| {
            // The lock serializes cooperating publishers and the entry was absent above, so
            // the target cannot exist; a rename that still finds one fails rather than mixing.
            fs::rename(&stage, &dir).map_err(io_error)?;
            sync_dir(&ns).map_err(io_error)
        });
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&stage); // the publication error is the one to report
        return Err(error);
    }
    Ok(Published {
        path: dir.join(executable_name()),
        outcome: match quarantined {
            Some(quarantined) => Outcome::Recovered { quarantined },
            None => Outcome::Installed,
        },
    })
}

fn stage_entry(stage: &Path, source: &Path, digest: &str) -> Result<(), PublishError> {
    let io_error = |error: io::Error| PublishError::Io {
        dir: stage.to_path_buf(),
        source: error,
    };
    fs::create_dir(stage).map_err(io_error)?;
    let staged = stage.join(executable_name());
    // `fs::copy` clones on APFS and uses copy_file_range on Linux, so a large CLI is cheap.
    let size = fs::copy(source, &staged).map_err(io_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).map_err(io_error)?;
    }
    // Verify the bytes actually copied, not the source as hashed earlier.
    let installed = hash_reader(File::open(&staged).map_err(io_error)?).map_err(io_error)?;
    if installed != digest {
        return Err(PublishError::SourceChanged(source.to_path_buf()));
    }
    let receipt = Receipt {
        schema: RECEIPT_SCHEMA,
        source_sha256: digest.to_string(),
        installed_sha256: installed,
        size,
    };
    let receipt_path = stage.join(RECEIPT);
    fs::write(
        &receipt_path,
        serde_json::to_vec_pretty(&receipt).expect("receipt serializes"),
    )
    .map_err(io_error)?;
    for path in [&staged, &receipt_path] {
        File::open(path)
            .and_then(|file| file.sync_all())
            .map_err(io_error)?;
    }
    sync_dir(stage).map_err(io_error)
}

enum Entry {
    Absent,
    Intact,
    Broken,
    Symlink,
}

fn inspect(dir: &Path, digest: &str) -> Entry {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Entry::Absent,
        Err(_) => return Entry::Broken,
    };
    if meta.file_type().is_symlink() {
        return Entry::Symlink;
    }
    if !meta.is_dir() {
        return Entry::Broken;
    }
    let receipt = fs::read(dir.join(RECEIPT))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Receipt>(&bytes).ok());
    let executable = dir.join(executable_name());
    let intact = receipt.is_some_and(|receipt| {
        receipt.schema == RECEIPT_SCHEMA
            && receipt.source_sha256 == digest
            && fs::symlink_metadata(&executable)
                .is_ok_and(|meta| meta.is_file() && meta.len() == receipt.size)
            && file_digest(&executable).is_ok_and(|actual| actual == receipt.installed_sha256)
    });
    if intact { Entry::Intact } else { Entry::Broken }
}

/// The first symlinked directory among `home/bin` and the namespace, if any. Publication never
/// follows a redirect out of the machine home.
fn symlinked_component(home: &Path) -> Option<PathBuf> {
    [home.join("bin"), namespace(home)]
        .into_iter()
        .find(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()))
}

/// The SHA-256 of `path`, cached per process by file identity so repeated hook resolution in
/// one setup does not rehash a large binary.
fn file_digest(path: &Path) -> io::Result<String> {
    type Key = (PathBuf, u64, Option<SystemTime>);
    static CACHE: OnceLock<Mutex<HashMap<Key, String>>> = OnceLock::new();
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let key = (path.to_path_buf(), meta.len(), meta.modified().ok());
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok().and_then(|map| map.get(&key).cloned()) {
        return Ok(hit);
    }
    let digest = hash_reader(File::open(path)?)?;
    if let Ok(mut map) = cache.lock() {
        map.insert(key, digest.clone());
    }
    Ok(digest)
}

fn hash_reader(mut reader: impl Read) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Windows cannot open a directory as a file to flush it; NTFS orders the rename itself.
#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
#[path = "hook_cli_publisher_tests.rs"]
mod tests;
