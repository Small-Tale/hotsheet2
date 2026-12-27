//! HS2-CAJY7Q: machine-local billing configuration, containing references, never keys.
//! Configuration performs no credential lookup or provider request. Writers serialize
//! the entire read-modify-write; readers see an atomic, bounded, validated registry.
//!
//! HS2-RR7J5R: the provider billing reads themselves are provider-specific, so each
//! provider's client is a [`BillingClient`] that a first-party plugin crate registers here
//! (`hotsheet-ai-drive`'s `install()`, which keeps HS2-FDNC72's native in-process
//! fallback). A provider whose client nothing registered is not read. This module never
//! names a provider's client.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};

use hotsheet_sync::RwLockExt;
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::FileLock;
use hotsheet_ticketing::provider_usage::billing::ApiBillingReport;
use serde::{Deserialize, Serialize};

use crate::api_throughput::ApiProvider;

const FILE: &str = "provider-billing-shares.json";
const MAX_BYTES: u64 = 64 * 1024;
pub const MAX_SHARES: usize = 32;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingShare {
    pub provider: String,
    pub key_ref: String,
    pub binding: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_id: Option<String>,
}

/// A replacement, even with identical configuration, gets a new publication identity.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingShareEntry {
    pub generation: String,
    pub share: BillingShare,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: u32,
    shares: Vec<BillingShareEntry>,
}

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error("invalid billing provider, opaque binding, Admin reference or provider scope")]
    Invalid,
    #[error("the billing share registry is unreadable; repair it before changing shares")]
    Unreadable,
    #[error("could not publish the billing share registry")]
    Write,
    #[error("at most {MAX_SHARES} billing shares can be registered")]
    TooMany,
}

pub fn validate(share: &BillingShare) -> Result<(), ShareError> {
    let provider = ApiProvider::parse(&share.provider).ok_or(ShareError::Invalid)?;
    let reference = &share.key_ref;
    if !opaque_label(&share.binding, 64)
        || reference.is_empty()
        || reference.len() > 64
        || !reference
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(ShareError::Invalid);
    }
    if let Some(scope) = &share.scope_id {
        let prefix = match provider {
            ApiProvider::OpenAi => "proj_",
            ApiProvider::Anthropic => "wrkspc_",
        };
        if !scope.starts_with(prefix) || scope.len() <= prefix.len() || !opaque_label(scope, 128) {
            return Err(ShareError::Invalid);
        }
    }
    Ok(())
}

pub fn load_shares(home: &Path) -> Result<Vec<BillingShareEntry>, ShareError> {
    let file = match File::open(home.join(FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(ShareError::Unreadable),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ShareError::Unreadable)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ShareError::Unreadable);
    }
    let registry: Registry = serde_json::from_slice(&bytes).map_err(|_| ShareError::Unreadable)?;
    if registry.version != 1 || registry.shares.len() > MAX_SHARES {
        return Err(ShareError::Unreadable);
    }
    let mut identities = BTreeSet::new();
    let mut generations = BTreeSet::new();
    for entry in &registry.shares {
        validate(&entry.share).map_err(|_| ShareError::Unreadable)?;
        if entry.generation.len() != 32
            || !entry
                .generation
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !identities.insert((&entry.share.provider, &entry.share.binding))
            || !generations.insert(&entry.generation)
        {
            return Err(ShareError::Unreadable);
        }
    }
    Ok(registry.shares)
}

fn lock(home: &Path) -> Result<FileLock, ShareError> {
    std::fs::create_dir_all(home).map_err(|_| ShareError::Write)?;
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(home.join("provider-billing-shares.lock"))
        .map_err(|_| ShareError::Write)?;
    FileLock::acquire(file).map_err(|_| ShareError::Write)
}

pub fn upsert_share(home: &Path, share: BillingShare) -> Result<(), ShareError> {
    validate(&share)?;
    let _lock = lock(home)?;
    let mut shares = load_shares(home)?;
    shares.retain(|entry| {
        (entry.share.provider.as_str(), entry.share.binding.as_str())
            != (share.provider.as_str(), share.binding.as_str())
    });
    if shares.len() >= MAX_SHARES {
        return Err(ShareError::TooMany);
    }
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| ShareError::Write)?;
    let generation = random.iter().map(|byte| format!("{byte:02x}")).collect();
    shares.push(BillingShareEntry { generation, share });
    shares.sort_by(|a, b| {
        (&a.share.provider, &a.share.binding).cmp(&(&b.share.provider, &b.share.binding))
    });
    save(home, shares)
}

pub fn remove_share(home: &Path, provider: ApiProvider, binding: &str) -> Result<bool, ShareError> {
    if !opaque_label(binding, 64) {
        return Err(ShareError::Invalid);
    }
    let _lock = lock(home)?;
    let mut shares = load_shares(home)?;
    let before = shares.len();
    shares.retain(|entry| {
        (entry.share.provider.as_str(), entry.share.binding.as_str())
            != (provider.as_str(), binding)
    });
    let removed = before != shares.len();
    if removed {
        save(home, shares)?;
    }
    Ok(removed)
}

fn save(home: &Path, shares: Vec<BillingShareEntry>) -> Result<(), ShareError> {
    let bytes =
        serde_json::to_vec(&Registry { version: 1, shares }).map_err(|_| ShareError::Write)?;
    let mut staged = tempfile::NamedTempFile::new_in(home).map_err(|_| ShareError::Write)?;
    staged.write_all(&bytes).map_err(|_| ShareError::Write)?;
    staged.as_file().sync_all().map_err(|_| ShareError::Write)?;
    hotsheet_sync::files::persist(staged, home.join(FILE)).map_err(|_| ShareError::Write)?;
    #[cfg(unix)]
    File::open(home)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| ShareError::Write)?;
    Ok(())
}

const DAY: u64 = 24 * 60 * 60;
/// The host reads this many completed UTC days for each share.
pub const SHARE_RANGE_DAYS: u64 = 7;

/// `[start, end)` of the [`SHARE_RANGE_DAYS`] UTC days that ended before `now` (Unix
/// seconds). Today's unfinished day is never included.
pub fn share_range(now: u64) -> Option<(u64, u64)> {
    let end = now / DAY * DAY;
    Some((end.checked_sub(SHARE_RANGE_DAYS * DAY)?, end))
}

/// The keychain account of a purpose-bound Admin billing credential. Each provider has
/// its own versioned namespace, so a generic key, a workload key or the other provider's
/// Admin key can never be selected by reference (HS2-GBRC9J, HS2-1JGQBW).
pub fn admin_key_account(provider: ApiProvider, reference: &str) -> Option<String> {
    if reference.is_empty()
        || reference.len() > 64
        || !reference
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return None;
    }
    let namespace = match provider {
        ApiProvider::OpenAi => "openai-admin-billing:v1",
        ApiProvider::Anthropic => "anthropic-admin-billing:v1",
    };
    // The generic key registry disallows colons in aliases. No environment lookup is used.
    Some(format!("{namespace}:{reference}"))
}

/// An opaque local label: 1 to `max_len` ASCII letters, digits, hyphens or underscores.
pub fn opaque_label(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Unix seconds now, for a [`BillingRequest`].
pub fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// One billing read: a binding and optional provider scope over `[start_time, end_time)`
/// (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillingRequest {
    pub provider: ApiProvider,
    pub binding: String,
    pub scope_id: Option<String>,
    pub start_time: u64,
    pub end_time: u64,
    /// Unix seconds now; a provider whose range rules depend on today bounds them with it.
    pub now: u64,
}

/// One provider's billing client, served by a plugin crate (HS2-RR7J5R).
pub trait BillingClient: Send + Sync {
    /// The provider this client reads.
    fn provider(&self) -> ApiProvider;
    /// Why the provider's query rules refuse `request`, before any credential is read.
    fn check(&self, request: &BillingRequest) -> Result<(), String>;
    /// A bounded read with `key`, or `None` when `request` does not form a valid query.
    fn collect(&self, request: &BillingRequest, key: &SecretString) -> Option<ApiBillingReport>;
}

static CLIENTS: RwLock<Vec<&'static dyn BillingClient>> = RwLock::new(Vec::new());

/// Make `client` available in this process. Registering a provider again keeps the first.
pub fn register_client(client: &'static dyn BillingClient) {
    let mut clients = CLIENTS.write_or_recover();
    if !clients
        .iter()
        .any(|known| known.provider() == client.provider())
    {
        clients.push(client);
    }
}

/// The registered client for `provider`.
pub fn client(provider: ApiProvider) -> Option<&'static dyn BillingClient> {
    CLIENTS
        .read_or_recover()
        .iter()
        .copied()
        .find(|client| client.provider() == provider)
}

/// Why a billing request cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BillingError {
    /// The provider's query rules refuse the request; the message says which rule.
    #[error("{0}")]
    Query(String),
    /// No client for the provider is registered in this process.
    #[error("{} billing is not available in this build", .0.as_str())]
    Unsupported(ApiProvider),
}

/// Check `request` against its provider's query rules without reading a credential.
pub fn check(request: &BillingRequest) -> Result<(), BillingError> {
    client(request.provider)
        .ok_or(BillingError::Unsupported(request.provider))?
        .check(request)
        .map_err(BillingError::Query)
}

/// Read `request` with `key` through its provider's registered client; `None` when no
/// client is registered or the request does not form a valid query.
pub fn collect(request: &BillingRequest, key: &SecretString) -> Option<ApiBillingReport> {
    client(request.provider)?.collect(request, key)
}

/// Read one configured share for the trailing completed days with its resolved key.
/// `None` when the stored configuration no longer forms a valid provider query or no
/// client for its provider is registered.
pub fn collect_share(
    share: &BillingShare,
    key: &SecretString,
    now: u64,
) -> Option<ApiBillingReport> {
    let (start_time, end_time) = share_range(now)?;
    collect(
        &BillingRequest {
            provider: ApiProvider::parse(&share.provider)?,
            binding: share.binding.clone(),
            scope_id: share.scope_id.clone(),
            start_time,
            end_time,
            now,
        },
        key,
    )
}

#[cfg(test)]
#[path = "billing_share_tests.rs"]
mod tests;
