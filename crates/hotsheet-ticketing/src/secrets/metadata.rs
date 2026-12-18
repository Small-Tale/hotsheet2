//! HS2-HWC0FS: private stored-row format; public metadata stays generation-free.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ulid::Ulid;

use super::{KeyMetadata, SecretError};

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(super) struct Generation(Option<String>);

impl Generation {
    pub(super) fn fresh() -> Self {
        Self(Some(Ulid::new().to_string()))
    }
    pub(super) fn as_str(&self) -> Option<&str> {
        self.0.as_deref()
    }
    pub(super) fn is_missing(&self) -> bool {
        self.0.is_none()
    }
    fn parse(value: &str) -> Self {
        if value.len() == 26 && Ulid::from_string(value).is_ok_and(|id| id.to_string() == value) {
            Self(Some(value.into()))
        } else {
            Self::default()
        }
    }
}

// Invalid optional generations do not invalidate otherwise legitimate old rows.
// Consume/discard invalid shapes rather than retaining arbitrary private JSON.
impl<'de> Deserialize<'de> for Generation {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Generation;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an optional opaque credential generation")
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Generation, E> {
                Ok(Generation::parse(value))
            }
            fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Generation, E> {
                Ok(Generation::parse(&value))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Generation, E> {
                Ok(Generation::default())
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Generation, E> {
                Ok(Generation::default())
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Generation, E> {
                Ok(Generation::default())
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Generation, E> {
                Ok(Generation::default())
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Generation, E> {
                Ok(Generation::default())
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Generation, E> {
                Ok(Generation::default())
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut values: A,
            ) -> Result<Generation, A::Error> {
                while values.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(Generation::default())
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut values: A,
            ) -> Result<Generation, A::Error> {
                while values
                    .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
                    .is_some()
                {}
                Ok(Generation::default())
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[derive(Clone, Serialize, Deserialize)]
// A duplicate known credential_generation property is malformed, not a
// generation-less legacy row. Single invalid optional values remain compatible.
pub(super) struct StoredKeyMetadata {
    #[serde(flatten)]
    pub(super) metadata: KeyMetadata,
    #[serde(default, skip_serializing_if = "Generation::is_missing")]
    pub(super) credential_generation: Generation,
}

pub(super) type StoredMetadata = BTreeMap<String, StoredKeyMetadata>;

pub(super) fn decode(bytes: &[u8]) -> Result<StoredMetadata, serde_json::Error> {
    serde_json::from_slice(bytes)
}

/// The private directory beside `keys.json` that holds per-account operation locks and,
/// since HS2-67SP63, each account's pending-operation record.
pub(super) const ACCOUNT_DIRECTORY: &str = "key-metadata-locks";

pub(super) fn pending_name(account: &str) -> String {
    format!("{:x}.pending", Sha256::digest(account.as_bytes()))
}

fn pending_path(home: &Path, account: &str) -> std::path::PathBuf {
    home.join(ACCOUNT_DIRECTORY).join(pending_name(account))
}

/// HS2-67SP63: lock-free fence check. Any entry at the account's pending path fences its
/// stored value, including an unreadable one; only the owner clears it.
pub(super) fn recovery_required(home: &Path, account: &str) -> Result<bool, SecretError> {
    match std::fs::symlink_metadata(pending_path(home, account)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PendingKind {
    Set,
    Delete,
}

/// HS2-67SP63: one private, durable record of an account change whose backend outcome is
/// not yet confirmed. It never holds secret material.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PendingOperation {
    pub(super) version: u8,
    pub(super) account: String,
    pub(super) operation: PendingKind,
    pub(super) operation_id: String,
    /// A set's generation, published only after its backend call succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) generation: Option<String>,
    /// Whether a delete started with a metadata row, so its removal proves publication.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) row_existed: bool,
}

impl PendingOperation {
    pub(super) const VERSION: u8 = 1;

    pub(super) fn new(
        account: &str,
        operation: PendingKind,
        generation: &Generation,
        row_existed: bool,
    ) -> Self {
        Self {
            version: Self::VERSION,
            account: account.into(),
            operation,
            operation_id: Ulid::new().to_string(),
            generation: generation.as_str().map(str::to_owned),
            row_existed,
        }
    }

    /// Whether `map` already shows this operation's metadata publication.
    pub(super) fn published_in(&self, map: &StoredMetadata) -> bool {
        if self.version != Self::VERSION {
            return false;
        }
        match self.operation {
            PendingKind::Set => self.generation.as_deref().is_some_and(|generation| {
                map.get(&self.account)
                    .and_then(|row| row.credential_generation.as_str())
                    == Some(generation)
            }),
            PendingKind::Delete => self.row_existed && !map.contains_key(&self.account),
        }
    }
}

/// Opaque, non-serialized cache observation. It is not source/native authority.
#[derive(Clone)]
pub struct KeyMetadataCacheObservation {
    document: Option<[u8; 32]>,
    cacheable: bool,
    recovery_required: bool,
}

impl KeyMetadataCacheObservation {
    pub fn is_cacheable(&self) -> bool {
        self.cacheable
    }
    /// HS2-67SP63: the account has an unfinished change, so its stored value is fenced.
    pub fn recovery_required(&self) -> bool {
        self.recovery_required
    }
    /// Compare only the observed document and fence, not source identity or native material.
    pub fn same_document(&self, other: &Self) -> bool {
        self.document == other.document && self.recovery_required == other.recovery_required
    }
}

/// Read/hash/decode one byte image. Missing/invalid generations never enable a cache.
/// Public get semantics remain independent of malformed metadata: it disables this
/// optimization, while real file I/O errors still propagate to the caller.
pub fn key_metadata_cache_observation(
    home: &Path,
    account: &str,
) -> Result<KeyMetadataCacheObservation, SecretError> {
    // HS2-67SP63: read the fence first. A change publishes it before its backend call and
    // clears it only after metadata publication, so the document read cannot predate it.
    let recovery_required = recovery_required(home, account)?;
    match std::fs::read(home.join("keys.json")) {
        Ok(bytes) => {
            let cacheable = decode(&bytes)
                .ok()
                .and_then(|map| {
                    map.get(account).map(|entry| {
                        entry.metadata.provider == account
                            && !entry.credential_generation.is_missing()
                    })
                })
                .unwrap_or(false);
            Ok(KeyMetadataCacheObservation {
                document: Some(Sha256::digest(&bytes).into()),
                cacheable: cacheable && !recovery_required,
                recovery_required,
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(KeyMetadataCacheObservation {
                document: None,
                cacheable: false,
                recovery_required,
            })
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests;
