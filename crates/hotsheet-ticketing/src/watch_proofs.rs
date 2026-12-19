//! Process-local webhook watch proofs, published for the coordinator (HS2-SFQ7C0).
//!
//! A server reports a provider source's `watch` capability only after it verified and
//! re-read a signed delivery from that exact source during its current process
//! (HS2-SGQ183, HS2-J3N1TR). That proof lives in server memory, so a headless
//! coordinator could never see it. Each server therefore mirrors its proof set,
//! metadata only, to `<machine home>/coordination-watch/<pid>.json`.
//!
//! - **No secrets.** A proof names the connection, provider, locator and the webhook
//!   key *reference*; never a key value or a digest of one.
//! - **Process-scoped.** A proof counts only while the publishing server is live: an
//!   instance record under `<home>/instances` names its pid, that pid is alive, and the
//!   proof file is not older than the record (a restarted server that reused the pid
//!   starts without proofs).
//! - **Fail-closed.** An unreadable, malformed or foreign-schema file proves nothing.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// The directory under the machine home that holds the published proof files.
pub const WATCH_PROOF_DIR: &str = "coordination-watch";
const SCHEMA: u32 = 1;

/// One verified source, as the publishing server saw its configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchProof {
    pub connection_id: String,
    pub provider: String,
    pub locator: String,
    /// The webhook key reference the delivery was verified with (never its value).
    pub secret_ref: String,
    /// RFC 3339 UTC instant of the latest verified delivery.
    pub verified_at: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ProofFile {
    schema: u32,
    pid: u32,
    proofs: Vec<WatchProof>,
}

/// `<home>/coordination-watch`.
#[must_use]
pub fn proof_dir(home: &Path) -> PathBuf {
    home.join(WATCH_PROOF_DIR)
}

fn proof_path(home: &Path, pid: u32) -> PathBuf {
    proof_dir(home).join(format!("{pid}.json"))
}

/// Replace `pid`'s published proof set. An empty set removes the file.
pub fn publish(home: &Path, pid: u32, proofs: &[WatchProof]) -> io::Result<()> {
    let path = proof_path(home, pid);
    if proofs.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let mut sorted = proofs.to_vec();
    sorted.sort_by(|a, b| a.connection_id.cmp(&b.connection_id));
    let bytes = serde_json::to_vec_pretty(&ProofFile {
        schema: SCHEMA,
        pid,
        proofs: sorted,
    })
    .map_err(io::Error::other)?;
    std::fs::create_dir_all(proof_dir(home))?;
    let staged = path.with_extension(format!("{}.tmp", ulid::Ulid::new()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        hotsheet_sync::files::replace(&staged, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&staged); // best-effort cleanup
    }
    result
}

#[derive(Deserialize)]
struct InstancePid {
    pid: u32,
}

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    paths
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The proofs of every live server under `home`, by connection id. `alive` answers
/// whether a pid is a running process; it is injected so tests need no real processes.
pub fn live_proofs(home: &Path, alive: impl Fn(u32) -> bool) -> BTreeMap<String, Vec<WatchProof>> {
    // The newest instance record of each live pid: a proof older than it was published
    // by an earlier process that happened to hold the same pid.
    let mut registered: HashMap<u32, SystemTime> = HashMap::new();
    for path in json_files(&home.join("instances")) {
        let Some(record) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<InstancePid>(&text).ok())
        else {
            continue;
        };
        let Some(at) = modified(&path) else { continue };
        if alive(record.pid) {
            let entry = registered.entry(record.pid).or_insert(at);
            *entry = (*entry).max(at);
        }
    }
    let mut live: BTreeMap<String, Vec<WatchProof>> = BTreeMap::new();
    for path in json_files(&proof_dir(home)) {
        let Some(file) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<ProofFile>(&text).ok())
        else {
            continue;
        };
        if file.schema != SCHEMA || path.file_stem() != Some(file.pid.to_string().as_ref()) {
            continue;
        }
        let (Some(since), Some(at)) = (registered.get(&file.pid), modified(&path)) else {
            continue;
        };
        if at < *since {
            continue;
        }
        for proof in file.proofs {
            live.entry(proof.connection_id.clone())
                .or_default()
                .push(proof);
        }
    }
    live
}

#[cfg(test)]
#[path = "watch_proofs_tests.rs"]
mod tests;
