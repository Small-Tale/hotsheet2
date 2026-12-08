//! Machine-wide GitHub rate-limit cooldowns (HS2-4EHXXD).
//!
//! Every GitHub surface keys one advisory deadline by API host and a one-way token hash. The
//! ledger stores only a version and deadline under `HOTSHEET_HOME`; it never stores credentials,
//! host names, connection ids, or provider response text.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use hotsheet_sync::LockExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

const VERSION: u8 = 1;
const DEFAULT_DELAY_SECONDS: u64 = 60;
/// A plugin-host-only override that points first-party providers at the host's machine ledger.
pub const HOME_ENV: &str = "HOTSHEET_PROVIDER_RATE_LIMIT_HOME";
static FILES: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub struct GitHubRateLimitState {
    path: PathBuf,
}

#[derive(Debug, Deserialize, Serialize)]
struct Ledger {
    version: u8,
    limited_until_unix_seconds: u64,
}

impl GitHubRateLimitState {
    /// The persisted cooldown for one API host and token under an explicit machine home.
    #[must_use]
    pub fn at(home: &Path, api_base: &str, token: &str) -> Self {
        let identity = identity(api_base, token);
        Self {
            path: home
                .join("provider-rate-limits")
                .join("github")
                .join(format!("{identity}.json")),
        }
    }

    /// The persisted cooldown under the process's resolved Hot Sheet machine home.
    #[must_use]
    pub fn machine(api_base: &str, token: &str) -> Self {
        let home = std::env::var_os(HOME_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(hotsheet_ticketing::machine_home::hotsheet_home);
        Self::at(&home, api_base, token)
    }

    /// Seconds left on the current deadline. A damaged advisory ledger fails open.
    #[must_use]
    pub fn remaining(&self) -> Option<u64> {
        self.remaining_at(now_unix_seconds())
    }

    /// Deterministic form of [`Self::remaining`] for tests and callers with an observed clock.
    #[must_use]
    pub fn remaining_at(&self, now_unix_seconds: u64) -> Option<u64> {
        let _guard = FILES.lock_or_recover();
        let _file_guard = lock(&self.path).ok()?;
        let ledger = read(&self.path)?;
        if ledger.limited_until_unix_seconds <= now_unix_seconds {
            let _ = fs::remove_file(&self.path); // best-effort cleanup
            None
        } else {
            Some(ledger.limited_until_unix_seconds - now_unix_seconds)
        }
    }

    /// Extend the deadline by at least `delay_seconds`. Persistence failure stays advisory.
    pub fn record(&self, delay_seconds: u64) -> io::Result<()> {
        self.record_at(now_unix_seconds(), delay_seconds)
    }

    /// Deterministic form of [`Self::record`]. Concurrent processes keep the later deadline;
    /// atomic replacement prevents readers from observing a partial document.
    pub fn record_at(&self, now_unix_seconds: u64, delay_seconds: u64) -> io::Result<()> {
        let _guard = FILES.lock_or_recover();
        let _file_guard = lock(&self.path)?;
        let deadline = now_unix_seconds.saturating_add(delay_seconds.max(1));
        let deadline = read(&self.path)
            .map(|ledger| ledger.limited_until_unix_seconds.max(deadline))
            .unwrap_or(deadline);
        let parent = self.path.parent().expect("the cooldown path has a parent");
        fs::create_dir_all(parent)?;
        let bytes = serde_json::to_vec(&Ledger {
            version: VERSION,
            limited_until_unix_seconds: deadline,
        })
        .map_err(io::Error::other)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(&bytes)?;
        staged.flush()?;
        hotsheet_sync::files::persist(staged, &self.path)?;
        Ok(())
    }
}

fn lock(path: &Path) -> io::Result<hotsheet_ticketing::FileLock> {
    let parent = path.parent().expect("the cooldown path has a parent");
    fs::create_dir_all(parent)?;
    let lock_path = path.with_extension("lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    hotsheet_ticketing::FileLock::acquire(file)
}

/// GitHub's rate-limit delay for a response, including the shipped 60-second fallback.
#[must_use]
pub fn delay_seconds(
    status: u16,
    headers: &HashMap<String, String>,
    body: &str,
    now_unix_seconds: u64,
) -> Option<u64> {
    let number = |name: &str| header(headers, name)?.trim().parse::<u64>().ok();
    let limited = status == 429
        || (status == 403
            && (number("x-ratelimit-remaining") == Some(0)
                || header(headers, "retry-after").is_some()
                || body.to_ascii_lowercase().contains("rate limit")));
    limited.then(|| {
        number("retry-after")
            .or_else(|| {
                number("x-ratelimit-reset")
                    .map(|reset| reset.saturating_sub(now_unix_seconds).max(1))
            })
            .unwrap_or(DEFAULT_DELAY_SECONDS)
            .max(1)
    })
}

fn identity(api_base: &str, token: &str) -> String {
    let host = Url::parse(api_base)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_ascii_lowercase();
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| api_base.trim().to_ascii_lowercase());
    let mut hash = Sha256::new();
    hash.update(host.as_bytes());
    hash.update([0]);
    hash.update(token.as_bytes());
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn header<'a>(headers: &'a HashMap<String, String>, name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn read(path: &Path) -> Option<Ledger> {
    let bytes = fs::read(path).ok()?;
    let ledger: Ledger = serde_json::from_slice(&bytes).ok()?;
    (ledger.version == VERSION).then_some(ledger)
}

fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_4ehxxd_deadlines_expire_extend_and_repair_damaged_state() {
        let home = tempfile::tempdir().unwrap();
        let state = GitHubRateLimitState::at(home.path(), "https://api.github.com", "token-a");
        assert_eq!(state.remaining_at(100), None);
        state.record_at(100, 20).unwrap();
        state.record_at(101, 5).unwrap();
        assert_eq!(state.remaining_at(110), Some(10));
        assert_eq!(state.remaining_at(120), None);

        fs::create_dir_all(state.path.parent().unwrap()).unwrap();
        fs::write(&state.path, b"not json").unwrap();
        assert_eq!(state.remaining_at(120), None);
        state.record_at(120, 7).unwrap();
        assert_eq!(state.remaining_at(123), Some(4));
    }

    #[test]
    fn hs2_4ehxxd_tokens_and_hosts_are_independent_and_never_persisted() {
        let home = tempfile::tempdir().unwrap();
        let first = GitHubRateLimitState::at(home.path(), "https://api.github.com", "token-a");
        let same = GitHubRateLimitState::at(home.path(), "https://api.github.com/v3", "token-a");
        let other_token =
            GitHubRateLimitState::at(home.path(), "https://api.github.com", "token-b");
        let other_host =
            GitHubRateLimitState::at(home.path(), "https://ghe.example.test", "token-a");
        first.record_at(50, 30).unwrap();
        assert_eq!(same.remaining_at(60), Some(20));
        assert_eq!(other_token.remaining_at(60), None);
        assert_eq!(other_host.remaining_at(60), None);

        let path = &first.path;
        let stored = fs::read_to_string(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        for private in ["token-a", "api.github.com"] {
            assert!(!stored.contains(private));
            assert!(!name.contains(private));
        }
    }

    #[test]
    fn hs2_4ehxxd_github_rate_limit_signals_share_one_delay_rule() {
        let headers = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        assert_eq!(delay_seconds(429, &headers(&[]), "", 100), Some(60));
        assert_eq!(
            delay_seconds(403, &headers(&[("Retry-After", "12")]), "", 100),
            Some(12)
        );
        assert_eq!(
            delay_seconds(
                403,
                &headers(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "140"),]),
                "",
                100,
            ),
            Some(40)
        );
        assert_eq!(
            delay_seconds(403, &headers(&[]), "rate limit exceeded", 100),
            Some(60)
        );
        assert_eq!(delay_seconds(403, &headers(&[]), "forbidden", 100), None);
    }
}
