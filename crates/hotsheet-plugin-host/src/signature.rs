//! Author signatures for third-party code-bearing plugins (HS2-A14SKY, docs/38 §38.7.1).
//!
//! A plugin author signs a package with their own Ed25519 key; there is no registry. The
//! detached signature file [`SIGNATURE_FILE`] at the package root lists every other file
//! with its size and SHA-256 and signs a canonical statement built from that list
//! ([`signed_payload`]). Verification rebuilds the statement from the listed entries,
//! checks the signature, and then compares the list with the package's files as read by
//! [`plugin_snapshot`], so it can say which file or the manifest changed.
//!
//! Which key is trusted is decided on first consent by [`crate::TrustStore`] (TOFU); this
//! module only answers "is this package validly signed, by which key, expiring when".

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use hotsheet_ticketing::plugin_digest::{PluginSnapshot, plugin_snapshot};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair as _, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::manifest::MANIFEST_FILE;

/// The detached signature's file name at the package root.
pub const SIGNATURE_FILE: &str = "hotsheet-plugin.sig";
/// The signature format, also the signed statement's first line (domain separation).
pub const SIGNATURE_FORMAT: &str = "hotsheet-plugin-signature/v1";
/// The key file format written by [`generate_key`].
pub const KEY_FORMAT: &str = "hotsheet-plugin-key/v1";
/// The only algorithm v1 accepts.
pub const ALGORITHM: &str = "ed25519";
/// A signature file larger than this is refused unread (a package has at most 2000
/// files, each entry well under 200 bytes).
const MAX_SIGNATURE_BYTES: u64 = 1024 * 1024;

/// The on-disk signature file. Unknown fields are refused so a v1 reader never ignores
/// something a later format means to be checked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureFile {
    pub format: String,
    pub algorithm: String,
    /// Base64 of the 32-byte Ed25519 public key.
    pub public_key: String,
    pub plugin_id: String,
    pub plugin_version: String,
    /// RFC 3339.
    pub signed_at: String,
    /// RFC 3339, copied from the key file; `None` for a key without expiry.
    pub key_expires_at: Option<String>,
    /// Every package file except this one, strictly ascending by path bytes.
    pub files: Vec<SignedFile>,
    /// Base64 of the 64-byte Ed25519 signature over [`signed_payload`].
    pub signature: String,
}

/// One signed file entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedFile {
    pub path: String,
    pub size: u64,
    /// Lowercase hex SHA-256 of the file's bytes.
    pub sha256: String,
}

/// An author's private key file. Written with owner-only permissions; Hot Sheet never
/// stores it, and it never enters the OS keychain.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyFile {
    format: String,
    algorithm: String,
    /// Base64 PKCS#8 v2 document from `ring`.
    pkcs8: String,
    public_key: String,
    expires_at: Option<String>,
}

/// A verified signer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signer {
    /// `ed25519:` plus the lowercase hex SHA-256 of the raw public key.
    pub fingerprint: String,
    /// Base64 raw public key.
    pub public_key: String,
    /// RFC 3339, when the key declares one.
    pub key_expires_at: Option<String>,
    pub signed_at: String,
}

/// What a package's signature says, before any machine trust decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureStatus {
    /// No signature file.
    Unsigned,
    /// Validly signed and matching every file; the key has not expired at `now`.
    Signed(Signer),
    /// Present but unusable. Consent refuses the package.
    Invalid(SignatureProblem),
}

/// Why a signature is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureProblem {
    /// The file is not a well-formed v1 signature.
    Malformed(String),
    /// The Ed25519 signature does not verify over the listed entries.
    BadSignature,
    /// `manifest.toml` differs from the signed manifest.
    ManifestChanged,
    /// A listed file differs from its signed size or digest.
    FileChanged(String),
    /// A file is present that the signature does not list.
    FileAdded(String),
    /// A listed file is missing.
    FileRemoved(String),
    /// The signature names a different plugin id or version than the manifest.
    WrongPlugin(String),
    /// The key expired (at `now`, or before the signature was made).
    Expired { fingerprint: String, at: String },
    /// The package holds a symbolic link, which is never signed.
    Symlink(String),
}

impl std::fmt::Display for SignatureProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(why) => write!(f, "the signature file is malformed: {why}"),
            Self::BadSignature => write!(f, "the signature does not verify"),
            Self::ManifestChanged => write!(f, "{MANIFEST_FILE} changed after it was signed"),
            Self::FileChanged(path) => write!(f, "{path} changed after it was signed"),
            Self::FileAdded(path) => write!(f, "{path} was added after the package was signed"),
            Self::FileRemoved(path) => {
                write!(f, "{path} was removed after the package was signed")
            }
            Self::WrongPlugin(why) => write!(f, "the signature is for another plugin: {why}"),
            Self::Expired { fingerprint, at } => {
                write!(f, "signing key {fingerprint} expired at {at}")
            }
            Self::Symlink(path) => write!(f, "{path} is a symbolic link and cannot be signed"),
        }
    }
}

/// `ed25519:<hex sha256 of the raw key>`.
pub fn fingerprint(public_key: &[u8]) -> String {
    format!("{ALGORITHM}:{}", hex(&Sha256::digest(public_key)))
}

/// Whether `text` is a fingerprint in the form [`fingerprint`] prints.
pub fn is_fingerprint(text: &str) -> bool {
    text.strip_prefix("ed25519:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Parses an RFC 3339 time, or a bare `YYYY-MM-DD` as that day's start in UTC.
pub fn parse_time(text: &str) -> Result<OffsetDateTime, String> {
    if let Ok(at) = OffsetDateTime::parse(text, &Rfc3339) {
        return Ok(at);
    }
    let date_only = text.len() == 10
        && text.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    date_only
        .then(|| OffsetDateTime::parse(&format!("{text}T00:00:00Z"), &Rfc3339).ok())
        .flatten()
        .ok_or_else(|| format!("{text:?} is not an RFC 3339 time or YYYY-MM-DD date"))
}

/// Formats `at` as second-precision RFC 3339 UTC.
pub fn format_time(at: OffsetDateTime) -> String {
    let at = at
        .to_offset(time::UtcOffset::UTC)
        .replace_nanosecond(0)
        .unwrap_or(at);
    at.format(&Rfc3339).unwrap_or_else(|_| at.to_string())
}

/// A signing key loaded from a key file.
pub struct SigningKey {
    pair: Ed25519KeyPair,
    expires_at: Option<String>,
}

impl SigningKey {
    /// The key's fingerprint.
    pub fn fingerprint(&self) -> String {
        fingerprint(self.pair.public_key().as_ref())
    }

    /// The expiry the key file declares.
    pub fn expires_at(&self) -> Option<&str> {
        self.expires_at.as_deref()
    }
}

/// Writes a new Ed25519 key file at `out` with owner-only permissions and returns its
/// fingerprint. Refuses to replace an existing file.
pub fn generate_key(out: &Path, expires_at: Option<OffsetDateTime>) -> Result<String, String> {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| "key generation failed")?;
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| "key generation failed")?;
    let file = KeyFile {
        format: KEY_FORMAT.to_string(),
        algorithm: ALGORITHM.to_string(),
        pkcs8: BASE64.encode(pkcs8.as_ref()),
        public_key: BASE64.encode(pair.public_key().as_ref()),
        expires_at: expires_at.map(format_time),
    };
    let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut handle = options
        .open(out)
        .map_err(|e| format!("{}: {e}", out.display()))?;
    std::io::Write::write_all(&mut handle, &bytes)
        .map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(fingerprint(pair.public_key().as_ref()))
}

/// Reads a key file written by [`generate_key`].
pub fn load_key(path: &Path) -> Result<SigningKey, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: KeyFile = serde_json::from_slice(&bytes)
        .map_err(|e| format!("{} is not a plugin signing key: {e}", path.display()))?;
    if file.format != KEY_FORMAT || file.algorithm != ALGORITHM {
        return Err(format!(
            "{} is not a {KEY_FORMAT} {ALGORITHM} key",
            path.display()
        ));
    }
    let pkcs8 = BASE64
        .decode(&file.pkcs8)
        .map_err(|_| format!("{}: the key is not base64", path.display()))?;
    let pair = Ed25519KeyPair::from_pkcs8(&pkcs8)
        .map_err(|_| format!("{}: the key is not a valid Ed25519 key", path.display()))?;
    if BASE64.encode(pair.public_key().as_ref()) != file.public_key {
        return Err(format!(
            "{}: the public key does not match the private key",
            path.display()
        ));
    }
    if let Some(at) = &file.expires_at {
        parse_time(at).map_err(|e| format!("{}: expires_at {e}", path.display()))?;
    }
    Ok(SigningKey {
        pair,
        expires_at: file.expires_at,
    })
}

/// The canonical statement an author signs. Each header is one `name value` line; files
/// follow as `<sha256> <size> <path>` lines in the order given, which [`parse`] requires
/// to be strictly ascending by path bytes. Paths never contain control characters, so a
/// line can never be forged by a crafted name.
pub fn signed_payload(file: &SignatureFile) -> Vec<u8> {
    let mut out = String::new();
    let mut line = |name: &str, value: &str| {
        out.push_str(name);
        out.push(' ');
        out.push_str(value);
        out.push('\n');
    };
    line("format", SIGNATURE_FORMAT);
    line("algorithm", &file.algorithm);
    line("public-key", &file.public_key);
    line("plugin-id", &file.plugin_id);
    line("plugin-version", &file.plugin_version);
    line("signed-at", &file.signed_at);
    line(
        "key-expires-at",
        file.key_expires_at.as_deref().unwrap_or("none"),
    );
    line("files", &file.files.len().to_string());
    for entry in &file.files {
        out.push_str(&format!("{} {} {}\n", entry.sha256, entry.size, entry.path));
    }
    out.into_bytes()
}

/// Signs `dir` with `key` at `now` and writes [`SIGNATURE_FILE`]. An existing signature
/// file is replaced; it is never part of what is signed.
pub fn sign(dir: &Path, key: &SigningKey, now: OffsetDateTime) -> Result<Signer, String> {
    if let Some(at) = key.expires_at() {
        let expires = parse_time(at)?;
        if expires <= now {
            return Err(format!("signing key {} expired at {at}", key.fingerprint()));
        }
    }
    let manifest = crate::code_plugin::read_source(dir).map_err(|e| format!("{e:#}"))?;
    crate::code_plugin::validate_package_files(dir).map_err(|e| format!("{e:#}"))?;
    let snapshot = plugin_snapshot(dir).map_err(|e| e.to_string())?;
    let files: Vec<SignedFile> = snapshot
        .files
        .iter()
        .filter(|f| f.path != SIGNATURE_FILE)
        .map(|f| SignedFile {
            path: f.path.clone(),
            size: f.size,
            sha256: hex(&f.sha256),
        })
        .collect();
    for entry in &files {
        check_path(&entry.path)?;
    }
    let mut file = SignatureFile {
        format: SIGNATURE_FORMAT.to_string(),
        algorithm: ALGORITHM.to_string(),
        public_key: BASE64.encode(key.pair.public_key().as_ref()),
        plugin_id: manifest.id,
        plugin_version: manifest.version,
        signed_at: format_time(now),
        key_expires_at: key.expires_at.clone(),
        files,
        signature: String::new(),
    };
    file.signature = BASE64.encode(key.pair.sign(&signed_payload(&file)).as_ref());
    let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
    let path = dir.join(SIGNATURE_FILE);
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Signer {
        fingerprint: key.fingerprint(),
        public_key: file.public_key,
        key_expires_at: file.key_expires_at,
        signed_at: file.signed_at,
    })
}

/// A signed path is relative, `/`-separated, has no empty, `.` or `..` component and no
/// control character.
fn check_path(path: &str) -> Result<(), String> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if bad {
        Err(format!("unsafe signed path {path:?}"))
    } else {
        Ok(())
    }
}

/// Parses and structurally validates signature file bytes.
pub fn parse(bytes: &[u8]) -> Result<SignatureFile, SignatureProblem> {
    let malformed = SignatureProblem::Malformed;
    let file: SignatureFile =
        serde_json::from_slice(bytes).map_err(|e| malformed(e.to_string()))?;
    if file.format != SIGNATURE_FORMAT {
        return Err(malformed(format!("unknown format {:?}", file.format)));
    }
    if file.algorithm != ALGORITHM {
        return Err(malformed(format!("unknown algorithm {:?}", file.algorithm)));
    }
    let key = BASE64
        .decode(&file.public_key)
        .map_err(|_| malformed("public_key is not base64".into()))?;
    if key.len() != 32 {
        return Err(malformed("public_key is not 32 bytes".into()));
    }
    let signature = BASE64
        .decode(&file.signature)
        .map_err(|_| malformed("signature is not base64".into()))?;
    if signature.len() != 64 {
        return Err(malformed("signature is not 64 bytes".into()));
    }
    for (name, value) in [
        ("plugin_id", &file.plugin_id),
        ("plugin_version", &file.plugin_version),
    ] {
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err(malformed(format!(
                "{name} is empty or has control characters"
            )));
        }
    }
    parse_time(&file.signed_at).map_err(|e| malformed(format!("signed_at {e}")))?;
    if let Some(at) = &file.key_expires_at {
        parse_time(at).map_err(|e| malformed(format!("key_expires_at {e}")))?;
    }
    let mut previous: Option<&str> = None;
    for entry in &file.files {
        check_path(&entry.path).map_err(malformed)?;
        if entry.path == SIGNATURE_FILE {
            return Err(malformed(format!("{SIGNATURE_FILE} lists itself")));
        }
        if entry.sha256.len() != 64
            || !entry
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(malformed(format!(
                "{}: sha256 is not lowercase hex",
                entry.path
            )));
        }
        if previous.is_some_and(|p| p.as_bytes() >= entry.path.as_bytes()) {
            return Err(malformed(
                "files are not in strictly ascending path order".into(),
            ));
        }
        previous = Some(&entry.path);
    }
    if !file.files.iter().any(|f| f.path == MANIFEST_FILE) {
        return Err(malformed(format!("{MANIFEST_FILE} is not signed")));
    }
    Ok(file)
}

/// Verifies `dir` against its signature file as read in `snapshot`, at time `now`.
/// `manifest_id` and `manifest_version` come from the manifest whose bytes `snapshot`
/// hashed. Pure apart from reading the signature file, so repeating it gives the same
/// answer and changes nothing.
pub fn verify_snapshot(
    dir: &Path,
    snapshot: &PluginSnapshot,
    manifest_id: &str,
    manifest_version: &str,
    now: OffsetDateTime,
) -> SignatureStatus {
    let Some(entry) = snapshot.files.iter().find(|f| f.path == SIGNATURE_FILE) else {
        return SignatureStatus::Unsigned;
    };
    if entry.symlink {
        return SignatureStatus::Invalid(SignatureProblem::Symlink(SIGNATURE_FILE.into()));
    }
    if entry.size > MAX_SIGNATURE_BYTES {
        return SignatureStatus::Invalid(SignatureProblem::Malformed(format!(
            "larger than {MAX_SIGNATURE_BYTES} bytes"
        )));
    }
    let bytes = match std::fs::read(dir.join(SIGNATURE_FILE)) {
        Ok(bytes) => bytes,
        Err(e) => return SignatureStatus::Invalid(SignatureProblem::Malformed(e.to_string())),
    };
    // The bytes checked must be the bytes the snapshot (and so the approval digest) saw.
    if <[u8; 32]>::from(Sha256::digest(&bytes)) != entry.sha256 {
        return SignatureStatus::Invalid(SignatureProblem::FileChanged(SIGNATURE_FILE.into()));
    }
    match verify_bytes(&bytes, snapshot, manifest_id, manifest_version, now) {
        Ok(signer) => SignatureStatus::Signed(signer),
        Err(problem) => SignatureStatus::Invalid(problem),
    }
}

fn verify_bytes(
    bytes: &[u8],
    snapshot: &PluginSnapshot,
    manifest_id: &str,
    manifest_version: &str,
    now: OffsetDateTime,
) -> Result<Signer, SignatureProblem> {
    let file = parse(bytes)?;
    let key = BASE64
        .decode(&file.public_key)
        .map_err(|_| SignatureProblem::Malformed("public_key is not base64".into()))?;
    let signature = BASE64
        .decode(&file.signature)
        .map_err(|_| SignatureProblem::Malformed("signature is not base64".into()))?;
    UnparsedPublicKey::new(&ED25519, &key)
        .verify(&signed_payload(&file), &signature)
        .map_err(|_| SignatureProblem::BadSignature)?;
    let fingerprint = fingerprint(&key);
    // The signed list against the package, manifest first so its change is named as such.
    let actual: Vec<_> = snapshot
        .files
        .iter()
        .filter(|f| f.path != SIGNATURE_FILE)
        .collect();
    if let Some(link) = actual.iter().find(|f| f.symlink) {
        return Err(SignatureProblem::Symlink(link.path.clone()));
    }
    let same = |signed: &SignedFile, path: &str| {
        actual
            .iter()
            .find(|f| f.path == path)
            .is_some_and(|f| f.size == signed.size && hex(&f.sha256) == signed.sha256)
    };
    if let Some(signed) = file.files.iter().find(|f| f.path == MANIFEST_FILE)
        && !same(signed, MANIFEST_FILE)
    {
        return Err(SignatureProblem::ManifestChanged);
    }
    for signed in &file.files {
        if !actual.iter().any(|f| f.path == signed.path) {
            return Err(SignatureProblem::FileRemoved(signed.path.clone()));
        }
        if !same(signed, &signed.path) {
            return Err(SignatureProblem::FileChanged(signed.path.clone()));
        }
    }
    if let Some(extra) = actual
        .iter()
        .find(|f| !file.files.iter().any(|s| s.path == f.path))
    {
        return Err(SignatureProblem::FileAdded(extra.path.clone()));
    }
    if file.plugin_id != manifest_id || file.plugin_version != manifest_version {
        return Err(SignatureProblem::WrongPlugin(format!(
            "signed {} {}, manifest {manifest_id} {manifest_version}",
            file.plugin_id, file.plugin_version
        )));
    }
    if let Some(at) = &file.key_expires_at {
        let expires = parse_time(at).map_err(SignatureProblem::Malformed)?;
        let signed = parse_time(&file.signed_at).map_err(SignatureProblem::Malformed)?;
        if expires <= now || expires <= signed {
            return Err(SignatureProblem::Expired {
                fingerprint,
                at: at.clone(),
            });
        }
    }
    Ok(Signer {
        fingerprint,
        public_key: file.public_key,
        key_expires_at: file.key_expires_at,
        signed_at: file.signed_at,
    })
}

/// Reads `dir` once and verifies its signature at `now`: the digest the verdict is
/// about, with the verdict. An unsigned package is hashed without per-file digests, as
/// [`hotsheet_ticketing::plugin_digest::plugin_digest`] always has; a signature file that
/// appears during that read is refused as a change rather than silently ignored.
pub fn verify_dir(dir: &Path, now: OffsetDateTime) -> Result<(String, SignatureStatus), String> {
    let present = || std::fs::symlink_metadata(dir.join(SIGNATURE_FILE)).is_ok();
    if !present() {
        let digest =
            hotsheet_ticketing::plugin_digest::plugin_digest(dir).map_err(|e| e.to_string())?;
        if present() {
            return Err(format!(
                "{SIGNATURE_FILE} appeared while the package was read"
            ));
        }
        return Ok((digest, SignatureStatus::Unsigned));
    }
    let snapshot = plugin_snapshot(dir).map_err(|e| e.to_string())?;
    let status = match snapshot_manifest(dir, &snapshot) {
        Ok((id, version)) => verify_snapshot(dir, &snapshot, &id, &version, now),
        Err(why) => SignatureStatus::Invalid(SignatureProblem::Malformed(why)),
    };
    Ok((snapshot.digest, status))
}

/// The id and version of the manifest whose bytes `snapshot` hashed.
pub(crate) fn snapshot_manifest(
    dir: &Path,
    snapshot: &PluginSnapshot,
) -> Result<(String, String), String> {
    let entry = snapshot
        .files
        .iter()
        .find(|f| f.path == MANIFEST_FILE && !f.symlink)
        .ok_or_else(|| format!("{} has no {MANIFEST_FILE}", dir.display()))?;
    let bytes = std::fs::read(dir.join(MANIFEST_FILE))
        .map_err(|e| format!("{}: {e}", dir.join(MANIFEST_FILE).display()))?;
    if <[u8; 32]>::from(Sha256::digest(&bytes)) != entry.sha256 {
        return Err(format!("{MANIFEST_FILE} changed while it was read"));
    }
    let table: toml::Table = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| format!("{MANIFEST_FILE} is not valid TOML"))?;
    let field = |name: &str| {
        table
            .get(name)
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("{MANIFEST_FILE} has no {name}"))
    };
    Ok((field("id")?, field("version")?))
}
