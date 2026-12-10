//! A stat-validated memo of the started tickets that claim attribution may need
//! (HS2-J5AG96).
//!
//! [`crate::metrics::active_ticket_for_workers`] runs on every Claude hook, every AI
//! turn and every Codex rollout record. HS2-MWZWGZ cut each call to a 4 KiB frontmatter
//! read per ticket file. Opening every file still cost about 100-175 ms on a
//! 6,500-ticket store (release build, loaded host), over the route's 100 ms budget.
//! Listing the tree and `stat`ing every file costs about 27 ms on the same store.
//!
//! [`ClaimCandidateCache`] follows [`crate::CorruptTicketCache`] (HS2-KYSBT2): every
//! lookup lists and `stat`s the ticket tree, and only re-reads files whose stamp
//! changed. It never trusts a file watcher, so it is never staler than the disk. That
//! covers edits made while the server was down, `git pull`s, other processes' claims and
//! releases, and events a watcher missed. An entry observed within [`RACY_WINDOW`] of its
//! modification is re-read on the next lookup, so a same-size rewrite inside one
//! timestamp tick is not missed.
//!
//! What is cached depends only on a file's bytes, never on which workers ask:
//! - a plain `status:` other than `started` rules the file out for every worker;
//! - any other file is parsed once: a healthy ticket is kept whole (started tickets are
//!   few), and a parse failure keeps the file's plain `claimed_by:` so a lookup can still
//!   skip a corrupt file that another worker holds.
//!
//! A read failure other than "not found" is never cached. It makes the answer ambiguous
//! (`None`), exactly as the uncached [`FsStore::started_tickets_claimed_by`] does.

use crate::corrupt_cache::{FileStamp, RACY_WINDOW};
use crate::store::{
    CLAIM_SCAN_HEAD_BYTES, FsStore, StoreError, frontmatter_value, is_plain_slug, read_head_lines,
};
use hotsheet_model::Ticket;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// What one ticket file can contribute to claim attribution, for any set of workers.
#[derive(Debug, Clone)]
enum Candidate {
    /// A plain non-started status: never anyone's live claim.
    RuledOut,
    /// A healthy ticket that may be started.
    Parsed(Box<Ticket>),
    /// A file that failed to parse. `holder` is its plain `claimed_by:`, if any.
    Corrupt { holder: Option<String> },
}

#[derive(Debug, Clone)]
struct CachedCandidate {
    stamp: FileStamp,
    /// Re-read on the next lookup even when the stamp still matches.
    racy: bool,
    candidate: Candidate,
}

/// How one file was read when its cached entry could not be reused.
enum Observed {
    /// Deleted between listing and reading: it holds nothing now.
    Gone,
    /// Unreadable for another reason: the answer is ambiguous and nothing is cached.
    Unreadable,
    Read(Candidate),
}

/// Per-store memo of claim-attribution candidates, revalidated by `stat` on every
/// lookup. See the module documentation for the invalidation rules.
#[derive(Debug)]
pub struct ClaimCandidateCache {
    entries: HashMap<PathBuf, CachedCandidate>,
    racy_window: Duration,
    last_reads: usize,
}

impl Default for ClaimCandidateCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaimCandidateCache {
    /// An empty cache: the first lookup reads every ticket file.
    pub fn new() -> Self {
        Self::with_racy_window(RACY_WINDOW)
    }

    /// An empty cache with a custom racy window. Tests use [`Duration::ZERO`] to observe
    /// reuse of files they have just written.
    pub fn with_racy_window(racy_window: Duration) -> Self {
        Self {
            entries: HashMap::new(),
            racy_window,
            last_reads: 0,
        }
    }

    /// How many ticket files the most recent lookup read (the rest came from the cache).
    pub fn last_reads(&self) -> usize {
        self.last_reads
    }

    /// The same contract as [`FsStore::started_tickets_claimed_by`]: the healthy tickets
    /// one of `workers` may hold (the caller still checks status, holder and lease), or
    /// `None` when a file that may be such a claim could not be read or parsed. Every
    /// returned ticket's parsed `claimed_by` is one of `workers`.
    pub fn started_tickets_claimed_by(
        &mut self,
        store: &FsStore,
        workers: &[&str],
    ) -> Result<Option<Vec<Ticket>>, StoreError> {
        let paths = store.ticket_file_paths()?;
        let mut previous = std::mem::take(&mut self.entries);
        let mut out = Vec::new();
        let mut ambiguous = false;
        self.last_reads = 0;
        for path in paths {
            // Observe before reading: a write racing the read leaves a newer stamp, so
            // the next lookup re-reads the file.
            let observed_at = SystemTime::now();
            let stamp = std::fs::metadata(&path).ok().map(|m| FileStamp::of(&m));
            let reused = previous
                .remove(&path)
                .filter(|cached| !cached.racy && stamp.as_ref() == Some(&cached.stamp));
            let entry = match reused {
                Some(entry) => entry,
                None => {
                    self.last_reads += 1;
                    match (observe(store, &path), stamp) {
                        (Observed::Gone, _) => continue,
                        (Observed::Unreadable, _) => {
                            ambiguous = true;
                            continue;
                        }
                        // A file that cannot be stat'ed is used once and not cached.
                        (Observed::Read(candidate), None) => {
                            ambiguous |= contribute(&candidate, workers, &mut out);
                            continue;
                        }
                        (Observed::Read(candidate), Some(stamp)) => CachedCandidate {
                            racy: stamp.is_racy(observed_at, self.racy_window),
                            stamp,
                            candidate,
                        },
                    }
                }
            };
            ambiguous |= contribute(&entry.candidate, workers, &mut out);
            self.entries.insert(path, entry);
        }
        if ambiguous {
            return Ok(None);
        }
        out.sort_by_key(|ticket| ticket.id);
        Ok(Some(out))
    }
}

/// Add `candidate` to `out` when one of `workers` holds it; `true` when it is a corrupt
/// file that may hide such a claim.
fn contribute(candidate: &Candidate, workers: &[&str], out: &mut Vec<Ticket>) -> bool {
    match candidate {
        Candidate::RuledOut => false,
        Candidate::Parsed(ticket) => {
            if ticket
                .claimed_by
                .as_deref()
                .is_some_and(|holder| workers.contains(&holder))
            {
                out.push((**ticket).clone());
            }
            false
        }
        Candidate::Corrupt { holder } => holder
            .as_deref()
            .is_none_or(|holder| workers.contains(&holder)),
    }
}

fn plain(text: &str, key: &str) -> Option<String> {
    frontmatter_value(text, key).filter(|value| is_plain_slug(value))
}

fn status_rules_out(text: &str) -> bool {
    plain(text, "status").is_some_and(|status| status != "started")
}

fn observe(store: &FsStore, path: &std::path::Path) -> Observed {
    let read = |result: std::io::Result<String>| match result {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(Observed::Gone),
        Err(_) => Err(Observed::Unreadable),
    };
    // Most files are decided by their leading block, as in the uncached walk.
    let head = match read(read_head_lines(path, CLAIM_SCAN_HEAD_BYTES)) {
        Ok(head) => head,
        Err(observed) => return observed,
    };
    if status_rules_out(&head) {
        return Observed::Read(Candidate::RuledOut);
    }
    let text = match read(std::fs::read_to_string(path)) {
        Ok(text) => text,
        Err(observed) => return observed,
    };
    if status_rules_out(&text) {
        return Observed::Read(Candidate::RuledOut);
    }
    Observed::Read(match store.parse_ticket_text(path, &text) {
        Ok(ticket) => Candidate::Parsed(Box::new(ticket)),
        Err(_) => Candidate::Corrupt {
            holder: plain(&text, "claimed_by"),
        },
    })
}

#[cfg(test)]
#[path = "claim_cache_tests.rs"]
mod tests;
