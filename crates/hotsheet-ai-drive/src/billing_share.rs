//! HS2-CAJY7Q: machine-local billing configuration, containing references, never keys.
//! Configuration performs no credential lookup or provider request. Writers serialize
//! the entire read-modify-write; readers see an atomic, bounded, validated registry.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use hotsheet_ticketing::FileLock;
use hotsheet_ticketing::provider_usage::billing::ApiBillingReport;
use serde::{Deserialize, Serialize};

use crate::openai_billing::opaque_label;
use hotsheet_aitools::api_throughput::ApiProvider;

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

/// Read one configured share for the trailing completed days with its resolved key.
/// `None` when the stored configuration no longer forms a valid provider query.
pub fn collect_share(
    share: &BillingShare,
    key: &hotsheet_sync::secret::SecretString,
    now: u64,
) -> Option<ApiBillingReport> {
    let (start, end) = share_range(now)?;
    match ApiProvider::parse(&share.provider)? {
        ApiProvider::OpenAi => {
            let query = crate::openai_billing::BillingQuery::new(
                share.binding.clone(),
                share.scope_id.clone(),
                start,
                end,
            )
            .ok()?;
            Some(ApiBillingReport::OpenAi(crate::openai_billing::collect(
                &query, key,
            )))
        }
        ApiProvider::Anthropic => {
            let query = crate::anthropic_billing::BillingQuery::new(
                share.binding.clone(),
                share.scope_id.clone(),
                start,
                end,
                now,
            )
            .ok()?;
            Some(ApiBillingReport::Anthropic(
                crate::anthropic_billing::collect(&query, key),
            ))
        }
    }
}

#[cfg(test)]
#[path = "billing_share_tests.rs"]
mod tests;
