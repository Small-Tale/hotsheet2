//! The trust gate for code-bearing plugins (docs/38 §38.7). Approving a plugin records the
//! digest of its whole directory (`plugin_digest`, shared with notifier and claim-backend
//! approvals); every spawn recomputes it, and any added, removed or edited file refuses
//! to start until the user trusts the plugin again.
//!
//! **Signers (HS2-A14SKY, §38.7.1).** A package with an author signature
//! ([`crate::signature`]) has its key pinned on first consent (TOFU). A later package of
//! the same id signed by another key, or no longer signed, is refused until the person
//! re-consents with "accept new signer". A revoked or expired key is refused at consent
//! and before every spawn. Unsigned packages stay allowed and are labelled unsigned.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use hotsheet_sync::files;
use hotsheet_ticketing::{FileLock, plugin_digest::plugin_digest};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::signature::{self, SignatureProblem, SignatureStatus, Signer};

/// The approvals file, relative to the machine's Hot Sheet home.
pub const APPROVALS_FILE: &str = "plugins/approvals.json";

const SCHEMA: u32 = 1;

/// Why a plugin may not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustError {
    /// The plugin has never been approved on this machine.
    NotApproved { id: String, digest: String },
    /// The plugin's files changed since it was approved.
    Changed {
        id: String,
        approved: String,
        current: String,
    },
    /// The directory or the approvals file could not be read.
    Unreadable(String),
    /// The package's signature file is present but refused (HS2-A14SKY): malformed, not
    /// verifying, or a file or the manifest changed after signing.
    SignatureInvalid { id: String, reason: String },
    /// The package is signed by a different key than the one pinned on first consent, or
    /// is no longer signed. `None` means unsigned.
    SignerChanged {
        id: String,
        pinned: Option<String>,
        current: Option<String>,
    },
    /// The signing key expired.
    KeyExpired {
        id: String,
        fingerprint: String,
        at: String,
    },
    /// The signing key was revoked on this machine.
    KeyRevoked { id: String, fingerprint: String },
}

impl std::fmt::Display for TrustError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TrustError::NotApproved { id, .. } => write!(
                f,
                "plugin {id} is not trusted on this machine; review it, then run `hotsheet-cli plugin trust {id}`"
            ),
            TrustError::Changed { id, .. } => write!(
                f,
                "plugin {id} changed since it was trusted; review it, then run `hotsheet-cli plugin trust {id}`"
            ),
            TrustError::Unreadable(why) => write!(f, "plugin trust could not be checked: {why}"),
            TrustError::SignatureInvalid { id, reason } => {
                write!(
                    f,
                    "plugin {id} has an invalid signature: {reason}; nothing was trusted"
                )
            }
            TrustError::SignerChanged {
                id,
                pinned,
                current,
            } => write!(
                f,
                "plugin {id} was trusted as {} but is now {}; review it, then run \
                 `hotsheet-cli plugin trust {id} --accept-new-signer`",
                signer_label(pinned.as_deref()),
                signer_label(current.as_deref()),
            ),
            TrustError::KeyExpired {
                id,
                fingerprint,
                at,
            } => write!(f, "plugin {id}'s signing key {fingerprint} expired at {at}"),
            TrustError::KeyRevoked { id, fingerprint } => write!(
                f,
                "plugin {id}'s signing key {fingerprint} is revoked on this machine"
            ),
        }
    }
}

impl std::error::Error for TrustError {}

impl TrustError {
    /// The short trust state `plugin info` and `plugin list` show for this refusal.
    pub fn state(&self) -> String {
        match self {
            TrustError::NotApproved { .. } => "not trusted".to_string(),
            TrustError::Changed { .. } => "changed since trusted".to_string(),
            TrustError::Unreadable(why) => format!("unknown ({why})"),
            TrustError::SignatureInvalid { reason, .. } => format!("signature invalid ({reason})"),
            TrustError::SignerChanged { .. } => "signer changed since trusted".to_string(),
            TrustError::KeyExpired { .. } => "signing key expired".to_string(),
            TrustError::KeyRevoked { .. } => "signing key revoked".to_string(),
        }
    }
}

fn signer_label(fingerprint: Option<&str>) -> String {
    fingerprint.map_or_else(|| "unsigned".to_string(), |fp| format!("signed by {fp}"))
}

/// Schema 1 with additive signer fields (HS2-A14SKY): an approvals file written before
/// signing reads as unsigned approvals with no pins.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Approvals {
    schema: u32,
    #[serde(default)]
    approvals: BTreeMap<String, Approval>,
    /// The signer pinned on first consent, per plugin id. Kept when a plugin is removed,
    /// so reinstalling it under another key still needs explicit re-consent.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pins: BTreeMap<String, PinnedSigner>,
    /// Keys revoked on this machine, by fingerprint.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    revoked_keys: BTreeMap<String, RevokedKey>,
}

/// One recorded approval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub digest: String,
    /// The signer of the approved bytes; `None` for an unsigned package (HS2-A14SKY).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<PinnedSigner>,
}

/// A signer key as pinned by consent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedSigner {
    pub fingerprint: String,
    pub public_key: String,
    /// The earliest expiry this key has declared to this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_expires_at: Option<String>,
}

/// A locally revoked key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokedKey {
    pub revoked_at: String,
}

/// How a package's signer compares with this machine's pin for its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinState {
    /// No pin and unsigned: labelled unsigned, nothing to pin.
    Unsigned,
    /// No pin yet: this consent pins the signer.
    New,
    /// Signed by the pinned key.
    Matches,
    /// Signed by another key, or unsigned where a key is pinned.
    Changed { pinned: PinnedSigner },
}

/// What consent shows about a package's signature (HS2-A14SKY).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignerReview {
    pub status: SignatureStatus,
    pub pin: PinState,
    /// The signer's key is revoked on this machine.
    pub revoked: bool,
    /// The expiry that applies: the earlier of the signature's and the pin's for the
    /// same key.
    pub key_expires_at: Option<String>,
    /// `key_expires_at` has passed.
    pub expired: bool,
}

impl SignerReview {
    /// The signer, when the signature verified.
    pub fn signer(&self) -> Option<&Signer> {
        match &self.status {
            SignatureStatus::Signed(signer) => Some(signer),
            _ => None,
        }
    }

    /// The hard refusal consent shows, if any. A changed signer is not a hard refusal:
    /// explicit re-consent accepts it.
    pub fn refusal(&self, id: &str) -> Option<TrustError> {
        match &self.status {
            SignatureStatus::Unsigned => None,
            SignatureStatus::Invalid(SignatureProblem::Expired { fingerprint, at }) => {
                Some(TrustError::KeyExpired {
                    id: id.to_string(),
                    fingerprint: fingerprint.clone(),
                    at: at.clone(),
                })
            }
            SignatureStatus::Invalid(problem) => Some(TrustError::SignatureInvalid {
                id: id.to_string(),
                reason: problem.to_string(),
            }),
            SignatureStatus::Signed(signer) if self.revoked => Some(TrustError::KeyRevoked {
                id: id.to_string(),
                fingerprint: signer.fingerprint.clone(),
            }),
            SignatureStatus::Signed(signer) if self.expired => Some(TrustError::KeyExpired {
                id: id.to_string(),
                fingerprint: signer.fingerprint.clone(),
                at: self.key_expires_at.clone().unwrap_or_default(),
            }),
            SignatureStatus::Signed(_) => None,
        }
    }

    /// The re-consent a changed signer needs, if any.
    pub fn signer_change(&self, id: &str) -> Option<TrustError> {
        match &self.pin {
            PinState::Changed { pinned } => Some(TrustError::SignerChanged {
                id: id.to_string(),
                pinned: Some(pinned.fingerprint.clone()),
                current: self.signer().map(|s| s.fingerprint.clone()),
            }),
            _ => None,
        }
    }

    /// The disclosure's provenance for a third-party package.
    pub fn provenance(&self) -> String {
        match &self.status {
            SignatureStatus::Unsigned => "third-party (unsigned)".to_string(),
            SignatureStatus::Signed(signer) => format!(
                "third-party, signed by {}{}",
                signer.fingerprint,
                self.key_expires_at
                    .as_deref()
                    .map(|at| format!(" (key expires {at})"))
                    .unwrap_or_default()
            ),
            SignatureStatus::Invalid(_) => "third-party (signature refused)".to_string(),
        }
    }

    /// The disclosure's `signer:` line: what consent will do with this signer.
    pub fn describe(&self, id: &str) -> String {
        if let Some(refusal) = self.refusal(id) {
            return format!("refused: {refusal}");
        }
        match &self.pin {
            PinState::Unsigned => "none (unsigned; Hot Sheet cannot tell who made it)".to_string(),
            PinState::New => "new signer; trusting pins this key for later updates".to_string(),
            PinState::Matches => "matches the key pinned on first consent".to_string(),
            PinState::Changed { pinned } => format!(
                "CHANGED: pinned {} but this package is {}; trusting it needs --accept-new-signer",
                pinned.fingerprint,
                signer_label(self.signer().map(|s| s.fingerprint.as_str())),
            ),
        }
    }

    /// A stable word for the signer state, for JSON output.
    pub fn state(&self) -> &'static str {
        match (&self.status, &self.pin) {
            (SignatureStatus::Invalid(_), _) => "invalid",
            (SignatureStatus::Signed(_), _) if self.revoked => "revoked",
            (SignatureStatus::Signed(_), _) if self.expired => "expired",
            (_, PinState::Changed { .. }) => "signer_changed",
            (SignatureStatus::Unsigned, _) => "unsigned",
            (SignatureStatus::Signed(_), PinState::Matches) => "pinned",
            (SignatureStatus::Signed(_), _) => "new_signer",
        }
    }
}

/// A package reviewed for consent: the digest to approve and its signer review, both
/// from one read of its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub digest: String,
    pub signer: SignerReview,
}

fn earlier(a: Option<&str>, b: Option<&str>) -> Option<String> {
    match (a, b) {
        (None, None) => None,
        (Some(x), None) | (None, Some(x)) => Some(x.to_string()),
        (Some(x), Some(y)) => {
            let (px, py) = (signature::parse_time(x), signature::parse_time(y));
            match (px, py) {
                (Ok(tx), Ok(ty)) if ty < tx => Some(y.to_string()),
                _ => Some(x.to_string()),
            }
        }
    }
}

fn expired_at(at: Option<&str>, now: OffsetDateTime) -> bool {
    // An unparseable stored expiry is treated as expired: fail closed.
    at.is_some_and(|at| signature::parse_time(at).map_or(true, |at| at <= now))
}

/// The machine's plugin approvals.
#[derive(Clone, Debug)]
pub struct TrustStore {
    path: PathBuf,
}

impl TrustStore {
    /// The store under `home` (the machine's `HOTSHEET_HOME`).
    pub fn new(home: &Path) -> Self {
        TrustStore {
            path: home.join(APPROVALS_FILE),
        }
    }

    /// The approvals file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Result<Approvals, TrustError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                let approvals: Approvals = serde_json::from_slice(&bytes)
                    .map_err(|e| TrustError::Unreadable(format!("{}: {e}", self.path.display())))?;
                if approvals.schema != SCHEMA {
                    return Err(TrustError::Unreadable(format!(
                        "{} has schema {}, expected {SCHEMA}",
                        self.path.display(),
                        approvals.schema
                    )));
                }
                Ok(approvals)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Approvals {
                schema: SCHEMA,
                ..Default::default()
            }),
            Err(e) => Err(TrustError::Unreadable(format!(
                "{}: {e}",
                self.path.display()
            ))),
        }
    }

    fn write(&self, approvals: &Approvals) -> Result<(), TrustError> {
        let unreadable =
            |e: std::io::Error| TrustError::Unreadable(format!("{}: {e}", self.path.display()));
        let parent = self.path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(unreadable)?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(unreadable)?;
        let bytes = serde_json::to_vec_pretty(approvals)
            .map_err(|e| TrustError::Unreadable(e.to_string()))?;
        file.write_all(&bytes).map_err(unreadable)?;
        files::persist(file, &self.path).map_err(unreadable)?;
        Ok(())
    }

    /// The current digest of `dir`.
    pub fn digest(dir: &Path) -> Result<String, TrustError> {
        plugin_digest(dir).map_err(|error| TrustError::Unreadable(error.to_string()))
    }

    /// The recorded approval for `id`, if any.
    pub fn approval(&self, id: &str) -> Result<Option<Approval>, TrustError> {
        Ok(self.read()?.approvals.get(id).cloned())
    }

    /// Records approval of `id` at its current contents and returns the digest.
    pub fn approve(&self, id: &str, dir: &Path) -> Result<String, TrustError> {
        self.approve_at(id, dir, None, false, OffsetDateTime::now_utc())
    }

    /// Records approval only if the package still has the digest the person reviewed.
    pub fn approve_reviewed(
        &self,
        id: &str,
        dir: &Path,
        digest: &str,
    ) -> Result<String, TrustError> {
        self.approve_at(id, dir, Some(digest), false, OffsetDateTime::now_utc())
    }

    /// [`Self::approve_reviewed`] with the person's answer to a changed signer: with
    /// `accept_new_signer`, a package signed by another key than the pinned one (or no
    /// longer signed) is approved and its signer replaces the pin (HS2-A14SKY).
    pub fn approve_consented(
        &self,
        id: &str,
        dir: &Path,
        digest: &str,
        accept_new_signer: bool,
    ) -> Result<String, TrustError> {
        self.approve_at(
            id,
            dir,
            Some(digest),
            accept_new_signer,
            OffsetDateTime::now_utc(),
        )
    }

    /// The consent review of `dir` for `id` now: see [`Self::review_at`].
    pub fn review(&self, id: &str, dir: &Path) -> Result<Review, TrustError> {
        self.review_at(id, dir, OffsetDateTime::now_utc())
    }

    /// Reads `dir` once and returns the digest consent approves with its signer review
    /// against this machine's pin and revocations at `now`. Changes nothing, so repeating
    /// it gives the same answer.
    pub fn review_at(
        &self,
        id: &str,
        dir: &Path,
        now: OffsetDateTime,
    ) -> Result<Review, TrustError> {
        let approvals = self.read()?;
        review_with(&approvals, id, dir, now)
    }

    /// Approval at time `now`: the single read under the approvals lock decides the
    /// digest and the signer together.
    pub fn approve_at(
        &self,
        id: &str,
        dir: &Path,
        expected: Option<&str>,
        accept_new_signer: bool,
        now: OffsetDateTime,
    ) -> Result<String, TrustError> {
        let _lock = self.lock()?;
        let mut approvals = self.read()?;
        let review = review_with(&approvals, id, dir, now)?;
        let digest = review.digest.clone();
        if let Some(expected) = expected
            && expected != digest
        {
            return Err(TrustError::Changed {
                id: id.to_string(),
                approved: expected.to_string(),
                current: digest,
            });
        }
        if let Some(refusal) = review.signer.refusal(id) {
            return Err(refusal);
        }
        if let Some(change) = review.signer.signer_change(id)
            && !accept_new_signer
        {
            return Err(change);
        }
        let pinned = review.signer.signer().map(|signer| PinnedSigner {
            fingerprint: signer.fingerprint.clone(),
            public_key: signer.public_key.clone(),
            key_expires_at: review.signer.key_expires_at.clone(),
        });
        match &pinned {
            Some(pin) => {
                approvals.pins.insert(id.to_string(), pin.clone());
            }
            None => {
                approvals.pins.remove(id);
            }
        }
        approvals.approvals.insert(
            id.to_string(),
            Approval {
                digest: digest.clone(),
                signer: pinned,
            },
        );
        self.write(&approvals)?;
        Ok(digest)
    }

    /// The signer pinned for `id`, if any.
    pub fn pin(&self, id: &str) -> Result<Option<PinnedSigner>, TrustError> {
        Ok(self.read()?.pins.get(id).cloned())
    }

    /// Every pin, by plugin id.
    pub fn pins(&self) -> Result<BTreeMap<String, PinnedSigner>, TrustError> {
        Ok(self.read()?.pins)
    }

    /// Every locally revoked key, by fingerprint.
    pub fn revoked_keys(&self) -> Result<BTreeMap<String, RevokedKey>, TrustError> {
        Ok(self.read()?.revoked_keys)
    }

    /// Revokes `fingerprint` on this machine: consent and every spawn refuse packages it
    /// signed. Returns whether it was newly revoked; repeating it changes nothing.
    pub fn revoke_key(&self, fingerprint: &str) -> Result<bool, TrustError> {
        self.revoke_key_at(fingerprint, OffsetDateTime::now_utc())
    }

    /// [`Self::revoke_key`] at `now`.
    pub fn revoke_key_at(
        &self,
        fingerprint: &str,
        now: OffsetDateTime,
    ) -> Result<bool, TrustError> {
        if !signature::is_fingerprint(fingerprint) {
            return Err(TrustError::Unreadable(format!(
                "{fingerprint:?} is not a key fingerprint (ed25519:<64 hex digits>)"
            )));
        }
        let _lock = self.lock()?;
        let mut approvals = self.read()?;
        if approvals.revoked_keys.contains_key(fingerprint) {
            return Ok(false);
        }
        approvals.revoked_keys.insert(
            fingerprint.to_string(),
            RevokedKey {
                revoked_at: signature::format_time(now),
            },
        );
        self.write(&approvals)?;
        Ok(true)
    }

    /// Removes `id`'s approval. Returns whether one existed. Its signer pin stays.
    pub fn revoke(&self, id: &str) -> Result<bool, TrustError> {
        let _lock = self.lock()?;
        let mut approvals = self.read()?;
        let existed = approvals.approvals.remove(id).is_some();
        if existed {
            self.write(&approvals)?;
        }
        Ok(existed)
    }

    fn lock(&self) -> Result<FileLock, TrustError> {
        let lock_path = self.path.with_extension("lock");
        let unreadable = |error: std::io::Error| {
            TrustError::Unreadable(format!("{}: {error}", lock_path.display()))
        };
        let parent = self.path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(unreadable)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(unreadable)?;
        FileLock::acquire(file).map_err(unreadable)
    }

    /// Checks that `dir` still matches `id`'s approval and that its signer is neither
    /// revoked nor expired.
    pub fn check(&self, id: &str, dir: &Path) -> Result<(), TrustError> {
        self.check_at(id, dir, None, OffsetDateTime::now_utc())
    }

    pub(crate) fn check_revision(
        &self,
        id: &str,
        dir: &Path,
        expected: Option<&str>,
    ) -> Result<(), TrustError> {
        self.check_at(id, dir, expected, OffsetDateTime::now_utc())
    }

    /// [`Self::check`] at `now`. Equal digests mean the signature file is the one consent
    /// verified, so only the approved signer's revocation and expiry are re-checked; the
    /// package is not hashed twice (HS2-A14SKY).
    pub fn check_at(
        &self,
        id: &str,
        dir: &Path,
        expected: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<(), TrustError> {
        let current = Self::digest(dir)?;
        if let Some(expected) = expected
            && expected != current
        {
            return Err(TrustError::Changed {
                id: id.to_string(),
                approved: expected.to_string(),
                current,
            });
        }
        let approvals = self.read()?;
        match approvals.approvals.get(id).cloned() {
            None => Err(TrustError::NotApproved {
                id: id.to_string(),
                digest: current,
            }),
            Some(approval) if approval.digest == current => match approval.signer {
                None => Ok(()),
                Some(signer) if approvals.revoked_keys.contains_key(&signer.fingerprint) => {
                    Err(TrustError::KeyRevoked {
                        id: id.to_string(),
                        fingerprint: signer.fingerprint,
                    })
                }
                Some(signer) if expired_at(signer.key_expires_at.as_deref(), now) => {
                    Err(TrustError::KeyExpired {
                        id: id.to_string(),
                        fingerprint: signer.fingerprint,
                        at: signer.key_expires_at.unwrap_or_default(),
                    })
                }
                Some(_) => Ok(()),
            },
            Some(approval) => Err(TrustError::Changed {
                id: id.to_string(),
                approved: approval.digest,
                current,
            }),
        }
    }
}

/// The review of `dir` against `approvals` at `now`.
fn review_with(
    approvals: &Approvals,
    id: &str,
    dir: &Path,
    now: OffsetDateTime,
) -> Result<Review, TrustError> {
    let (digest, status) = signature::verify_dir(dir, now).map_err(TrustError::Unreadable)?;
    let pinned = approvals.pins.get(id);
    let signer = match &status {
        SignatureStatus::Signed(signer) => Some(signer),
        _ => None,
    };
    let pin = match (pinned, signer, &status) {
        (_, _, SignatureStatus::Invalid(_)) => match pinned {
            Some(pinned) => PinState::Changed {
                pinned: pinned.clone(),
            },
            None => PinState::Unsigned,
        },
        (None, None, _) => PinState::Unsigned,
        (None, Some(_), _) => PinState::New,
        (Some(pinned), Some(signer), _) if pinned.fingerprint == signer.fingerprint => {
            PinState::Matches
        }
        (Some(pinned), _, _) => PinState::Changed {
            pinned: pinned.clone(),
        },
    };
    let key_expires_at = match (&pin, signer) {
        (PinState::Matches, Some(signer)) => earlier(
            signer.key_expires_at.as_deref(),
            pinned.and_then(|p| p.key_expires_at.as_deref()),
        ),
        (_, Some(signer)) => signer.key_expires_at.clone(),
        _ => None,
    };
    let revoked = signer.is_some_and(|s| approvals.revoked_keys.contains_key(&s.fingerprint));
    let expired = signer.is_some() && expired_at(key_expires_at.as_deref(), now);
    Ok(Review {
        digest,
        signer: SignerReview {
            status,
            pin,
            revoked,
            key_expires_at,
            expired,
        },
    })
}
