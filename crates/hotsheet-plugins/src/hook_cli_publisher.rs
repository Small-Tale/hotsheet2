//! Durable, content-keyed hook CLI installations under the machine home (HS2-0VVX4W).
//!
//! Generated AI-tool hooks name an absolute `hotsheet-cli`. An open session keeps that command
//! until it restarts, so the binary must outlive the build profile or install that ran setup.
//! Headless setup publishes the running CLI here, and every setup writer (CLI, server refresh,
//! the desktop host's server) selects the same artifact for the same bytes.
//!
//! Layout: `HOTSHEET_HOME/bin/hook-cli-v1/<raw sha256>/hotsheet-cli[.exe]` plus `receipt.json`.
//! An entry is immutable once published: an unchanged CLI reuses it without writing, a changed
//! CLI gets a new entry, and older entries stay while hooks or live sessions may still name them.
//! A broken entry is moved aside and republished. The desktop host's legacy `bin/hotsheet-cli`
//! file is a different path and is never touched here.
//!
//! Retention (HS2-3ZBFXX): every setup apply records the hook config files that name an entry in
//! `references.json` before writing them, and each publication prunes under the same lock. It
//! keeps the current entry, every entry a recorded config still names, and every entry this
//! module did not publish itself. An unreferenced entry is removed only once it has stayed
//! unreferenced for [`GRACE`], so sessions that still hold an older command keep working. Old
//! `.broken-*` quarantines, crashed `.stage-*` directories and `.prune-*` leftovers go too.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The versioned namespace directory under `HOTSHEET_HOME/bin`.
pub const NAMESPACE: &str = "hook-cli-v1";
const RECEIPT: &str = "receipt.json";
const LOCK: &str = ".publish.lock";
const RECEIPT_SCHEMA: u32 = 1;
const REFERENCES: &str = "references.json";
const REFERENCES_SCHEMA: u32 = 1;
/// How long an entry stays after nothing references it, and how long quarantined and recorded
/// state lasts (HS2-3ZBFXX). AI tools keep a session's hook command until the session restarts.
pub const GRACE: Duration = Duration::from_secs(24 * 60 * 60);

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
    let _lock = lock_namespace(&ns).map_err(io_error)?;
    let published = publish_locked(&ns, source, &digest, before_promote)?;
    // Retention is best effort: a failure keeps more entries, never fewer, and must not undo
    // a publication that already succeeded.
    let _ = prune_locked(
        &ns,
        &digest,
        published.outcome == Outcome::Installed,
        SystemTime::now(),
    );
    Ok(published)
}

fn lock_namespace(ns: &Path) -> io::Result<hotsheet_ticketing::FileLock> {
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(ns.join(LOCK))?;
    hotsheet_ticketing::FileLock::acquire(lock_file)
}

fn publish_locked(
    ns: &Path,
    source: &Path,
    digest: &str,
    before_promote: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<Published, PublishError> {
    let io_error = |source: io::Error| PublishError::Io {
        dir: ns.to_path_buf(),
        source,
    };
    let dir = ns.join(digest);
    let mut quarantined = None;
    match inspect(&dir, digest) {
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
    let result = stage_entry(&stage, source, digest)
        .and_then(|()| before_promote(&stage).map_err(io_error))
        .and_then(|()| {
            // The lock serializes cooperating publishers and the entry was absent above, so
            // the target cannot exist; a rename that still finds one fails rather than mixing.
            fs::rename(&stage, &dir).map_err(io_error)?;
            sync_dir(ns).map_err(io_error)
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
        sync_file(path).map_err(io_error)?;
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

/// What setup records about the entries hook configs name (HS2-3ZBFXX).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct References {
    schema: u32,
    /// Entries this module published. Only these are ever pruned: an entry published before
    /// tracking existed, or by another writer, may be named by configs nobody recorded.
    #[serde(default)]
    tracked: BTreeSet<String>,
    /// Hook config files (absolute paths) that named an entry when setup wrote them.
    #[serde(default)]
    configs: BTreeMap<String, ConfigRecord>,
    /// When each tracked entry was first seen unreferenced, in Unix seconds.
    #[serde(default)]
    unreferenced_since: BTreeMap<String, u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ConfigRecord {
    digests: BTreeSet<String>,
    recorded_at: u64,
}

/// The entry digests a hook config's bytes name: every `hook-cli-v1` path segment followed by a
/// separator (escaped or not) and a 64-character lowercase SHA-256.
pub fn digests_named(contents: &[u8]) -> BTreeSet<String> {
    let needle = NAMESPACE.as_bytes();
    let mut found = BTreeSet::new();
    let mut at = 0;
    while let Some(offset) = contents[at..]
        .windows(needle.len())
        .position(|window| window == needle)
    {
        let mut cursor = at + offset + needle.len();
        at = cursor;
        let separators = contents[cursor..]
            .iter()
            .take_while(|byte| matches!(byte, b'/' | b'\\'))
            .count();
        if separators == 0 {
            continue;
        }
        cursor += separators;
        let hex = contents[cursor..]
            .iter()
            .take_while(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            .count();
        if hex == 64 {
            found.insert(String::from_utf8_lossy(&contents[cursor..cursor + 64]).into_owned());
        }
    }
    found
}

/// Record that setup is about to write each `(config, digests)` hook config naming those
/// entries under `home` (HS2-3ZBFXX). Setup calls this before the write, so pruning in another
/// process keeps the entries throughout the write. A home without the namespace has nothing to
/// protect and is left untouched.
pub fn record_configs(home: &Path, configs: &[(PathBuf, BTreeSet<String>)]) -> io::Result<()> {
    let configs: Vec<_> = configs
        .iter()
        .filter(|(path, digests)| path.is_absolute() && !digests.is_empty())
        .collect();
    let ns = namespace(home);
    if configs.is_empty() || !fs::symlink_metadata(&ns).is_ok_and(|meta| meta.is_dir()) {
        return Ok(());
    }
    if let Some(link) = symlinked_component(home) {
        return Err(io::Error::other(format!(
            "refusing to record hook configs through symlinked path {}",
            link.display()
        )));
    }
    let _lock = lock_namespace(&ns)?;
    let before = load_references(&ns);
    let mut references = before.clone();
    let now = unix_seconds(SystemTime::now());
    for (path, digests) in configs {
        references.configs.insert(
            path.to_string_lossy().into_owned(),
            ConfigRecord {
                digests: digests.clone(),
                recorded_at: now,
            },
        );
    }
    save_references(&ns, &before, &references)
}

/// Prune `home`'s namespace as of `now`, keeping `current` (HS2-3ZBFXX). Publication runs
/// the same pass under its lock; this entry point lets tests advance the clock. Returns the
/// names removed.
#[cfg(test)]
pub(crate) fn prune_at(home: &Path, current: &str, now: SystemTime) -> io::Result<Vec<String>> {
    let ns = namespace(home);
    let _lock = lock_namespace(&ns)?;
    prune_locked(&ns, current, false, now)
}

/// The retention pass. The caller holds the namespace lock. `installed` marks `current` as an
/// entry this module published. Every entry removal moves the directory aside first, so a
/// crash leaves a `.prune-*` leftover for the next pass, never a half-deleted entry.
fn prune_locked(
    ns: &Path,
    current: &str,
    installed: bool,
    now: SystemTime,
) -> io::Result<Vec<String>> {
    let before = load_references(ns);
    let mut references = before.clone();
    let now_s = unix_seconds(now);
    let grace = GRACE.as_secs();
    if installed {
        references.tracked.insert(current.to_string());
    }
    let mut referenced = BTreeSet::from([current.to_string()]);
    // An unreadable config may name any entry, so that pass removes no entry.
    let mut certain = true;
    references.configs.retain(|path, record| {
        let fresh = now_s.saturating_sub(record.recorded_at) < grace;
        if fresh {
            referenced.extend(record.digests.iter().cloned());
        }
        match fs::read(path) {
            Ok(bytes) => {
                let named = digests_named(&bytes);
                let keep = fresh || !named.is_empty();
                referenced.extend(named);
                keep
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => fresh,
            Err(_) => {
                certain = false;
                referenced.extend(record.digests.iter().cloned());
                true
            }
        }
    });

    let mut removed = Vec::new();
    for entry in fs::read_dir(ns)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        // Never follow or remove a redirect; publication refuses symlinked entries anyway.
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if name.starts_with(".stage-") || name.starts_with(".prune-") {
            // Under the lock no publisher is staging, so a stage is a crashed publication.
            if remove_leftover(&path, &meta).is_ok() {
                removed.push(name);
            }
        } else if name.starts_with(".broken-") {
            let quarantined_at = name
                .rsplit('-')
                .next()
                .and_then(|nanos| nanos.parse::<u128>().ok())
                .and_then(|nanos| u64::try_from(nanos / 1_000_000_000).ok())
                .or_else(|| meta.modified().ok().map(unix_seconds))
                .unwrap_or(now_s);
            if now_s.saturating_sub(quarantined_at) >= grace
                && remove_leftover(&path, &meta).is_ok()
            {
                removed.push(name);
            }
        } else if is_digest(&name) && meta.is_dir() {
            if referenced.contains(&name) {
                references.unreferenced_since.remove(&name);
                continue;
            }
            if !references.tracked.contains(&name) {
                continue;
            }
            let since = *references
                .unreferenced_since
                .entry(name.clone())
                .or_insert(now_s);
            if !certain || now_s.saturating_sub(since) < grace {
                continue;
            }
            let aside = ns.join(format!(".prune-{name}-{}", unique_suffix()));
            if fs::rename(&path, &aside).is_ok() {
                references.tracked.remove(&name);
                references.unreferenced_since.remove(&name);
                let _ = fs::remove_dir_all(&aside); // a leftover is retried by the next pass
                removed.push(name);
            }
        }
    }
    // Forget state for entries that no longer exist.
    references
        .tracked
        .retain(|digest| digest == current || ns.join(digest).is_dir());
    let tracked = references.tracked.clone();
    references
        .unreferenced_since
        .retain(|digest, _| tracked.contains(digest));
    save_references(ns, &before, &references)?;
    Ok(removed)
}

fn remove_leftover(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn is_digest(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn unix_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The recorded references. A missing or unreadable record starts empty, which tracks nothing
/// and therefore prunes no entry.
fn load_references(ns: &Path) -> References {
    fs::read(ns.join(REFERENCES))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<References>(&bytes).ok())
        .filter(|references| references.schema == REFERENCES_SCHEMA)
        .unwrap_or(References {
            schema: REFERENCES_SCHEMA,
            ..References::default()
        })
}

/// Replace the record atomically, and only when it changed, so a pass with nothing to do
/// writes nothing.
fn save_references(ns: &Path, before: &References, after: &References) -> io::Result<()> {
    if before == after {
        return Ok(());
    }
    let temp = ns.join(format!(".prune-references-{}", unique_suffix()));
    let bytes = serde_json::to_vec_pretty(after).expect("references serialize");
    let written = fs::write(&temp, bytes)
        .and_then(|()| sync_file(&temp))
        .and_then(|()| fs::rename(&temp, ns.join(REFERENCES)))
        .and_then(|()| sync_dir(ns));
    if written.is_err() {
        let _ = fs::remove_file(&temp); // the write error is the one to report
    }
    written
}

/// Flush a file's contents to disk. HS2-W485AT: the handle is opened for writing because
/// Windows `FlushFileBuffers` refuses a read-only handle with ERROR_ACCESS_DENIED.
fn sync_file(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()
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
