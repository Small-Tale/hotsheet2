//! HS2-V9JF3Z: a checkout's full registered identity can exceed a native path component.
//! Keep the existing short-ID directory names, and bind a reserved hashed directory name
//! to the exact long identity before creating any Job, result or notification-claim data.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::JobError;
use crate::model::{MAX_JOB_BYTES, MAX_TOKEN, validate_checkout_identity};

// The tilde is deliberately outside the accepted legacy checkout-token alphabet.
const LONG_PREFIX: &str = "~checkout-";
const IDENTITY_EXTENSION: &str = "checkout-id";

fn mapped_dir(root: &Path, checkout_id: &str) -> Result<PathBuf, JobError> {
    validate_checkout_identity(checkout_id)?;
    if checkout_id.len() <= MAX_TOKEN {
        return Ok(root.join(checkout_id));
    }
    let digest = Sha256::digest(checkout_id.as_bytes());
    Ok(root.join(format!("{LONG_PREFIX}{digest:x}")))
}

/// The sibling marker survives removal of individual records or the result queue's Jobs.
fn identity_path(dir: &Path) -> PathBuf {
    dir.with_extension(IDENTITY_EXTENSION)
}

fn read_identity(dir: &Path) -> Result<Option<String>, JobError> {
    let path = identity_path(dir);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() || metadata.len() > MAX_JOB_BYTES {
        return Err(JobError::Corrupt);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_JOB_BYTES + 1)
        .read_to_end(&mut bytes)?;
    let identity = String::from_utf8(bytes).map_err(|_| JobError::Corrupt)?;
    if validate_checkout_identity(&identity).is_err() || identity.len() <= MAX_TOKEN {
        return Err(JobError::Corrupt);
    }
    Ok(Some(identity))
}

fn directory_exists(dir: &Path) -> Result<bool, JobError> {
    match fs::symlink_metadata(dir) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err(JobError::Corrupt),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// A short name is its own binding. A long name can be absent, or be bound by the exact
/// identity marker. A directory without a valid marker cannot be adopted by a writer.
fn checked_dir(root: &Path, checkout_id: &str) -> Result<(PathBuf, bool), JobError> {
    let dir = mapped_dir(root, checkout_id)?;
    if checkout_id.len() <= MAX_TOKEN {
        return Ok((dir, true));
    }
    let mut identity = read_identity(&dir)?;
    let exists = directory_exists(&dir)?;
    if identity.is_none() && exists {
        // A concurrent first writer may have published the marker and created its data
        // directory between the two observations. Otherwise this is an orphan directory.
        identity = Some(read_identity(&dir)?.ok_or(JobError::Corrupt)?);
    }
    match identity {
        Some(stored) if stored == checkout_id => Ok((dir, true)),
        Some(_) => Err(JobError::Corrupt),
        None => Ok((dir, false)),
    }
}

/// The deterministic storage path, whether or not a checkout has Jobs yet. This read
/// never creates a directory or identity marker.
pub fn checkout_storage_dir(root: &Path, checkout_id: &str) -> Result<PathBuf, JobError> {
    checked_dir(root, checkout_id).map(|(dir, _)| dir)
}

/// Look up a checkout's storage binding without creating it. A short ID has its original
/// direct path, even before creation; an unbound long ID has no readable data directory.
pub fn bound_checkout_storage_dir(
    root: &Path,
    checkout_id: &str,
) -> Result<Option<PathBuf>, JobError> {
    checked_dir(root, checkout_id).map(|(dir, bound)| bound.then_some(dir))
}

/// Bind a long checkout ID before the caller creates any data directory. An interrupted
/// staging file grants no identity and an already-published marker can be reused after a
/// crash before directory creation. Concurrent writers can publish only one full marker.
pub fn prepare_checkout_storage_dir(root: &Path, checkout_id: &str) -> Result<PathBuf, JobError> {
    let (dir, bound) = checked_dir(root, checkout_id)?;
    if !bound {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(root)?;
        let mut staged = tempfile::NamedTempFile::new_in(root)?;
        staged.write_all(checkout_id.as_bytes())?;
        staged.as_file().sync_all()?;
        match staged.persist_noclobber(identity_path(&dir)) {
            Ok(_) => {}
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.error.into()),
        }
        // Check whichever complete marker won. A collision never becomes an alias.
        bound_checkout_storage_dir(root, checkout_id)?.ok_or(JobError::Corrupt)?;
    }
    // First writers and resumed marker-only bindings must make the directory entry
    // durable before creating data. An existing data directory has already crossed
    // that boundary, so ordinary operations do not need another directory sync.
    #[cfg(unix)]
    if checkout_id.len() > MAX_TOKEN && !dir.is_dir() {
        fs::File::open(root)?.sync_all()?;
    }
    Ok(dir)
}

/// The exact registered checkout IDs represented by the root's data directories. Invalid
/// or unbound reserved names have no recoverable identity and are never exposed as IDs.
pub(crate) fn checkout_ids(root: &Path) -> Result<Vec<String>, JobError> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(LONG_PREFIX) {
            let Ok(Some(identity)) = read_identity(&entry.path()) else {
                continue;
            };
            if mapped_dir(root, &identity).is_ok_and(|dir| dir == entry.path()) {
                ids.push(identity);
            }
        } else if name.len() <= MAX_TOKEN && validate_checkout_identity(&name).is_ok() {
            ids.push(name);
        }
    }
    ids.sort();
    Ok(ids)
}
