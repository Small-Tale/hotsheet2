//! Pull request wake signals, published by a server for the coordinator (HS2-SHA5NM).
//!
//! A server that verifies a signed `pull_request`, `pull_request_review` or `check_suite`
//! delivery cannot reach a headless integrator's `coordination next` wait directly. It
//! records the delivery's identity instead, one file per pull request, at
//! `<machine home>/coordination-pr-signals/<owner>__<name>__<number>.json`. The wait
//! watches this directory, and the pool snapshot reports a pull request whose latest
//! signal the integrator has not yet synced, so the cursor changes and the integrator
//! wakes to run `coordination pr-sync`.
//!
//! - **Identifiers only.** A signal names the repository, the pull request number, the
//!   event name and the delivery id. No title, body, review text or author.
//! - **Not authoritative.** A signal only says "read again"; `pr-sync` re-reads the pull
//!   request and its reviews from the code host before anything changes.
//! - **Fail-closed.** An unreadable, malformed or foreign-schema file is no signal.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The directory under the machine home that holds the published signal files.
pub const PR_SIGNAL_DIR: &str = "coordination-pr-signals";
const SCHEMA: u32 = 1;
const MAX_FIELD_CHARS: usize = 128;

/// One pull request's latest verified delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrSignal {
    pub schema: u32,
    /// `owner/name`, as the code host spelled it.
    pub repository: String,
    pub number: u64,
    /// The provider event name, for example `pull_request_review`.
    pub event: String,
    /// The provider's delivery id: a new delivery is a new signal.
    pub delivery: String,
    /// RFC 3339 UTC instant the server accepted the delivery.
    pub received_at: String,
}

/// `<home>/coordination-pr-signals`.
#[must_use]
pub fn signal_dir(home: &Path) -> PathBuf {
    home.join(PR_SIGNAL_DIR)
}

fn plain(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= MAX_FIELD_CHARS
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The signal file of one pull request, or `None` for a repository name that is not
/// exactly `owner/name` of plain characters (never a path).
#[must_use]
pub fn signal_path(home: &Path, repository: &str, number: u64) -> Option<PathBuf> {
    let (owner, name) = repository.split_once('/')?;
    if !plain(owner) || !plain(name) || owner.starts_with('.') || name.starts_with('.') {
        return None;
    }
    // Repository names are case-insensitive on the code host.
    let file = format!(
        "{}__{}__{number}.json",
        owner.to_ascii_lowercase(),
        name.to_ascii_lowercase()
    );
    Some(signal_dir(home).join(file))
}

/// Replace one pull request's signal with a newer delivery.
pub fn record(
    home: &Path,
    repository: &str,
    number: u64,
    event: &str,
    delivery: &str,
    received_at: &str,
) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid pull request signal");
    let path = signal_path(home, repository, number).ok_or_else(invalid)?;
    if !plain(event) || !plain(delivery) || number == 0 {
        return Err(invalid());
    }
    let bytes = serde_json::to_vec_pretty(&PrSignal {
        schema: SCHEMA,
        repository: repository.to_owned(),
        number,
        event: event.to_owned(),
        delivery: delivery.to_owned(),
        received_at: received_at.to_owned(),
    })
    .map_err(io::Error::other)?;
    std::fs::create_dir_all(signal_dir(home))?;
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

/// The latest signal of one pull request, or `None` when there is none or it is unreadable.
#[must_use]
pub fn read(home: &Path, repository: &str, number: u64) -> Option<PrSignal> {
    let path = signal_path(home, repository, number)?;
    let signal = serde_json::from_slice::<PrSignal>(&std::fs::read(path).ok()?).ok()?;
    (signal.schema == SCHEMA
        && signal.number == number
        && signal.repository.eq_ignore_ascii_case(repository))
    .then_some(signal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_sha5nm_signals_round_trip_by_pull_request_and_refuse_path_like_names() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(read(home.path(), "acme/widgets", 7), None);
        record(
            home.path(),
            "Acme/Widgets",
            7,
            "pull_request_review",
            "delivery-1",
            "2026-12-20T00:00:00Z",
        )
        .unwrap();
        let signal = read(home.path(), "acme/widgets", 7).unwrap();
        assert_eq!(signal.delivery, "delivery-1");
        assert_eq!(signal.event, "pull_request_review");
        assert_eq!(read(home.path(), "acme/widgets", 8), None);
        record(
            home.path(),
            "acme/widgets",
            7,
            "pull_request",
            "delivery-2",
            "2026-12-20T00:00:01Z",
        )
        .unwrap();
        assert_eq!(
            read(home.path(), "acme/widgets", 7).unwrap().delivery,
            "delivery-2"
        );
        for repository in ["../x", "a/../b", "a/b/c", "a", "/b", "a/.git", "a b/c"] {
            assert!(
                record(home.path(), repository, 1, "pull_request", "d", "t").is_err(),
                "{repository}"
            );
        }
        assert!(record(home.path(), "a/b", 1, "pull request", "d", "t").is_err());
        assert!(record(home.path(), "a/b", 0, "pull_request", "d", "t").is_err());
        // A malformed file is no signal.
        std::fs::write(signal_path(home.path(), "a/b", 3).unwrap(), b"{").unwrap();
        assert_eq!(read(home.path(), "a/b", 3), None);
    }
}
