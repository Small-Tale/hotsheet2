//! HS2-K8AJBK: the standing gate verdicts another machine pushed for a checkout
//! hosted here.
//!
//! Remote lines (HS2-KB2Y51) carry display facts only, so the owner machine's run and
//! gate records never reach the target. This is a separate, versioned, typed
//! projection with one verdict per ticket: red or clear, plus the run time that
//! orders it against other verdicts. No run, session, permission or decision
//! identifier travels. Entries are keyed by the authenticated requester, never by a
//! field in the body. A verdict is a display input for milestone risk; it carries no
//! gate or scheduling authority.
//!
//! The pure rules are [`VerdictFile::apply`] and [`VerdictFile::live`]; the registry
//! keeps one bounded machine-local file per checkout under
//! [`VERDICT_OBSERVATION_DIRECTORY`].

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::contract::valid_identifier;
use super::line_observations::{
    DEFAULT_OBSERVATION_TTL_MS, MAX_OBSERVATION_OWNERS, MAX_OBSERVATION_TTL_MS,
    MAX_PUSHES_PER_MINUTE, MIN_OBSERVATION_TTL_MS,
};
use super::storage::{Storage, decode};
use super::{OrchestrationError, TargetOpError};

/// Under `HOTSHEET_HOME`: one `<checkout>.json` per checkout with verdicts.
pub const VERDICT_OBSERVATION_DIRECTORY: &str = "orchestration-verdict-observations";
/// At most this many verdicts in one push.
pub const MAX_OBSERVED_VERDICTS: usize = 512;
const MAX_NATIVE_ID: usize = 256;
const MAX_REQUESTER: usize = 160;
const MINUTE_MS: u64 = 60_000;
const VERDICT_VERSION: u32 = 1;
const MAX_FILE_BYTES: usize = MAX_OBSERVATION_OWNERS * (MAX_OBSERVED_VERDICTS * 512 + 4096) + 4096;

/// A ticket's standing gate verdict on the owner machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateVerdict {
    /// The latest qualifying run has a failed gate.
    Red,
    /// The latest qualifying run has no failed gate.
    Clear,
}

/// One ticket's verdict, as the owner pushes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedVerdict {
    /// The ticket's source on the receiving checkout.
    pub connection_id: String,
    pub native_id: String,
    pub verdict: GateVerdict,
    /// When the qualifying run was created, which orders this verdict against others.
    pub ordered_at_ms: u64,
}

/// What an owner machine pushes for one checkout. Empty withdraws its verdicts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedVerdicts {
    /// Increases with every push from that machine; an older or repeated one is ignored.
    pub sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<u64>,
    #[serde(default)]
    pub verdicts: Vec<ObservedVerdict>,
}

/// What a push did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerdictOutcome {
    /// `stored`, `withdrawn` or `stale` (an older or repeated sequence; nothing changed).
    pub outcome: String,
    pub accepted: u32,
    /// Verdicts dropped because their source is not one of this checkout's.
    pub dropped: u32,
    /// Whether the checkout's effective verdicts changed, so milestone risk is reread.
    /// An identical renewal only extends the expiry and is not material.
    pub material: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerdictEntry {
    /// The authenticated requester that pushed these verdicts.
    pub requester: String,
    pub sequence: u64,
    pub received_at_ms: u64,
    pub expires_at_ms: u64,
    /// Sorted by source and ticket.
    pub verdicts: Vec<ObservedVerdict>,
    #[serde(default)]
    pub pushes_ms: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerdictFile {
    pub schema_version: u32,
    pub entries: Vec<VerdictEntry>,
}

impl Default for VerdictFile {
    fn default() -> Self {
        Self {
            schema_version: VERDICT_VERSION,
            entries: Vec::new(),
        }
    }
}

fn valid_requester(requester: &str) -> bool {
    !requester.is_empty()
        && requester.len() <= MAX_REQUESTER
        && requester.bytes().all(|byte| byte.is_ascii_graphic())
}

fn valid_native_id(native_id: &str) -> bool {
    !native_id.is_empty()
        && native_id.len() <= MAX_NATIVE_ID
        && !native_id.chars().any(char::is_control)
}

impl VerdictFile {
    fn prune(&mut self, now_ms: u64) {
        self.entries.retain(|entry| entry.expires_at_ms > now_ms);
        for entry in &mut self.entries {
            entry
                .pushes_ms
                .retain(|at| now_ms.saturating_sub(*at) < MINUTE_MS);
        }
    }

    fn needs_pruning(&self, now_ms: u64) -> bool {
        self.entries.is_empty()
            || self
                .entries
                .iter()
                .any(|entry| entry.expires_at_ms <= now_ms)
    }

    /// The live entries, in the order their requesters first pushed.
    pub fn live(&self, now_ms: u64) -> Vec<&VerdictEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.expires_at_ms > now_ms && !entry.verdicts.is_empty())
            .collect()
    }

    /// The earliest moment a live entry expires.
    pub fn next_expiry(&self, now_ms: u64) -> Option<u64> {
        self.live(now_ms)
            .into_iter()
            .map(|entry| entry.expires_at_ms)
            .min()
    }

    /// Apply one push from `requester` for a checkout whose sources are `sources`.
    pub fn apply(
        &mut self,
        requester: &str,
        post: ObservedVerdicts,
        sources: &[String],
        now_ms: u64,
    ) -> Result<VerdictOutcome, OrchestrationError> {
        if !valid_requester(requester) {
            return Err(OrchestrationError::Invalid(
                "authenticated requester required",
            ));
        }
        if post.verdicts.len() > MAX_OBSERVED_VERDICTS {
            return Err(OrchestrationError::Invalid("too many observed verdicts"));
        }
        let mut seen = BTreeSet::new();
        for verdict in &post.verdicts {
            valid_identifier(&verdict.connection_id)?;
            if !valid_native_id(&verdict.native_id) {
                return Err(OrchestrationError::Invalid("invalid observed ticket id"));
            }
            if !seen.insert((&verdict.connection_id, &verdict.native_id)) {
                return Err(OrchestrationError::Invalid("duplicate observed verdict"));
            }
        }
        self.prune(now_ms);
        let at = self
            .entries
            .iter()
            .position(|entry| entry.requester == requester);
        if let Some(at) = at {
            let entry = &self.entries[at];
            if post.sequence <= entry.sequence {
                return Ok(VerdictOutcome {
                    outcome: "stale".into(),
                    accepted: 0,
                    dropped: 0,
                    material: false,
                    expires_at_ms: Some(entry.expires_at_ms),
                });
            }
            if entry.pushes_ms.len() >= MAX_PUSHES_PER_MINUTE {
                return Err(OrchestrationError::TargetOperation(
                    TargetOpError::RateLimited,
                ));
            }
        }
        if post.verdicts.is_empty() {
            let material = at.is_some_and(|at| !self.entries[at].verdicts.is_empty());
            if let Some(at) = at {
                self.entries.remove(at);
            }
            return Ok(VerdictOutcome {
                outcome: "withdrawn".into(),
                accepted: 0,
                dropped: 0,
                material,
                expires_at_ms: None,
            });
        }
        if at.is_none() && self.entries.len() >= MAX_OBSERVATION_OWNERS {
            return Err(OrchestrationError::Capacity);
        }
        let ttl = post
            .ttl_ms
            .unwrap_or(DEFAULT_OBSERVATION_TTL_MS)
            .clamp(MIN_OBSERVATION_TTL_MS, MAX_OBSERVATION_TTL_MS);
        let offered = post.verdicts.len();
        let mut verdicts: Vec<ObservedVerdict> = post
            .verdicts
            .into_iter()
            .filter(|verdict| sources.contains(&verdict.connection_id))
            .collect();
        verdicts.sort();
        let accepted = verdicts.len();
        let material = at.is_none_or(|at| self.entries[at].verdicts != verdicts);
        let expires_at_ms = now_ms.saturating_add(ttl);
        let mut pushes_ms = at
            .map(|at| std::mem::take(&mut self.entries[at].pushes_ms))
            .unwrap_or_default();
        pushes_ms.push(now_ms);
        let entry = VerdictEntry {
            requester: requester.to_owned(),
            sequence: post.sequence,
            received_at_ms: now_ms,
            expires_at_ms,
            verdicts,
            pushes_ms,
        };
        match at {
            Some(at) => self.entries[at] = entry,
            None => self.entries.push(entry),
        }
        Ok(VerdictOutcome {
            outcome: "stored".into(),
            accepted: u32::try_from(accepted).unwrap_or(u32::MAX),
            dropped: u32::try_from(offered - accepted).unwrap_or(u32::MAX),
            material: material && (accepted > 0 || at.is_some()),
            expires_at_ms: Some(expires_at_ms),
        })
    }
}

/// The machine-local verdicts of every checkout hosted here.
#[derive(Clone)]
pub struct VerdictObservations {
    home: std::path::PathBuf,
}

impl VerdictObservations {
    pub fn new(home: &Path) -> Self {
        Self { home: home.into() }
    }

    /// The directory the expiry wake reads.
    pub fn directory(&self) -> std::path::PathBuf {
        self.home.join(VERDICT_OBSERVATION_DIRECTORY)
    }

    fn storage(&self, checkout_id: &str) -> Result<Storage, OrchestrationError> {
        valid_identifier(checkout_id)?;
        Ok(Storage::machine_named(
            &self.home,
            &format!("{VERDICT_OBSERVATION_DIRECTORY}/{checkout_id}.json"),
        ))
    }

    fn read_file(storage: &Storage) -> Result<Option<VerdictFile>, OrchestrationError> {
        let Some(bytes) = storage.read(MAX_FILE_BYTES)? else {
            return Ok(None);
        };
        let file: VerdictFile = decode(&bytes)?;
        if file.schema_version != VERDICT_VERSION {
            return Err(OrchestrationError::UnsupportedVersion {
                found: u64::from(file.schema_version),
            });
        }
        Ok(Some(file))
    }

    fn store(storage: &Storage, file: &VerdictFile) -> Result<(), OrchestrationError> {
        if file.entries.is_empty() {
            return match std::fs::remove_file(&storage.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.into()),
            };
        }
        let bytes = serde_json::to_vec(file).map_err(|_| OrchestrationError::Corrupt)?;
        storage.write(&bytes, MAX_FILE_BYTES)
    }

    /// Apply one push under the checkout's lock.
    pub fn put(
        &self,
        checkout_id: &str,
        requester: &str,
        post: ObservedVerdicts,
        sources: &[String],
        now_ms: u64,
    ) -> Result<VerdictOutcome, OrchestrationError> {
        let storage = self.storage(checkout_id)?;
        let _lock = storage.lock()?;
        let mut file = Self::read_file(&storage)?.unwrap_or_default();
        let outcome = file.apply(requester, post, sources, now_ms)?;
        if outcome.outcome != "stale" {
            Self::store(&storage, &file)?;
        }
        Ok(outcome)
    }

    /// The live entries for a checkout. A file that cannot be read shows none, and an
    /// expired entry is pruned under the lock on a best-effort basis.
    pub fn live(&self, checkout_id: &str, now_ms: u64) -> Vec<VerdictEntry> {
        let Ok(storage) = self.storage(checkout_id) else {
            return Vec::new();
        };
        let Ok(Some(file)) = Self::read_file(&storage) else {
            return Vec::new();
        };
        if file.needs_pruning(now_ms) {
            let _ = Self::prune_stored(&storage, now_ms);
        }
        file.live(now_ms).into_iter().cloned().collect()
    }

    fn prune_stored(storage: &Storage, now_ms: u64) -> Result<(), OrchestrationError> {
        let _lock = storage.lock()?;
        let Some(mut file) = Self::read_file(storage)? else {
            return Ok(());
        };
        if !file.needs_pruning(now_ms) {
            return Ok(());
        }
        file.prune(now_ms);
        Self::store(storage, &file)
    }

    /// Every checkout with a stored verdict and its earliest live expiry, for the
    /// server's expiry wake: a deadline to wait for, never a poll.
    pub fn deadlines(&self, now_ms: u64) -> Vec<(String, u64)> {
        let Ok(entries) = std::fs::read_dir(self.directory()) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let checkout = name.to_str()?.strip_suffix(".json")?.to_owned();
                let storage = self.storage(&checkout).ok()?;
                let file = Self::read_file(&storage).ok()??;
                Some((checkout, file.next_expiry(now_ms)?))
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "verdict_observations_tests.rs"]
mod tests;
