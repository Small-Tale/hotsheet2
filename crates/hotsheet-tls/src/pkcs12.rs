//! HS2-KQ8NEP: a device certificate packaged as one password-protected PKCS#12 (`.p12`) file,
//! for a device that imports a client identity through its operating system or browser instead
//! of the `hotsheet-pairing-bundle/v1` JSON: an iPhone or iPad (Settings profile install), macOS
//! Keychain Access, Firefox's certificate manager, or Chrome through the system store.
//!
//! The archive holds the device's leaf certificate, its private key and the project CA (the
//! chain), with the device name as the key's friendly name.
//!
//! **Algorithms.** Keys and certificates are encrypted with `pbeWithSHAAnd3-KeyTripleDES-CBC`
//! and the archive is authenticated with an HMAC-SHA1 MAC, 10,000 iterations each. This is the
//! set every importer we target accepts, including iOS and macOS releases before 17 and 14 and
//! older Android and Windows builds that refuse the PBES2/AES-256 + HMAC-SHA256 archives OpenSSL
//! 3 writes by default (OpenSSL's own `-legacy` flag exists for the same reason). The file's
//! protection comes from the passphrase: a generated one carries 120 bits from the operating
//! system's random source, and a chosen one must be at least [`MIN_PASSWORD_CHARS`] characters.

use p12_keystore::{Certificate, EncryptionAlgorithm, KeyStore, KeyStoreEntry, MacAlgorithm};
use sha2::{Digest, Sha256};

use crate::DeviceCert;

/// The shortest passphrase a person may choose for a `.p12` file.
pub const MIN_PASSWORD_CHARS: usize = 12;
/// The longest accepted passphrase; anything longer is almost certainly the wrong file.
pub const MAX_PASSWORD_CHARS: usize = 1024;
/// Key-derivation and MAC iterations.
const ITERATIONS: u64 = 10_000;
/// The PKCS#12 media type browsers and the desktop save a `.p12` download as.
pub const P12_MEDIA_TYPE: &str = "application/x-pkcs12";
/// What [`package_device`] writes, for documentation and CLI output.
pub const P12_ALGORITHM: &str = "pbeWithSHAAnd3-KeyTripleDES-CBC, HMAC-SHA1 MAC";

/// Lowercase Crockford base32: digits and letters without `i`, `l`, `o` or `u`, so a passphrase
/// read off a screen and typed on a phone has no look-alike characters.
const PASSPHRASE_ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
/// Characters per group and groups in a generated passphrase: 24 characters, 120 bits.
const PASSPHRASE_GROUP: usize = 4;
const PASSPHRASE_GROUPS: usize = 6;

/// Why a `.p12` package could not be made.
#[derive(Debug, thiserror::Error)]
pub enum Pkcs12Error {
    #[error("the .p12 passphrase is empty")]
    EmptyPassword,
    #[error(
        "the .p12 passphrase is too short: use at least {MIN_PASSWORD_CHARS} characters, or leave it out to generate one"
    )]
    ShortPassword,
    #[error("the .p12 passphrase is longer than {MAX_PASSWORD_CHARS} characters")]
    LongPassword,
    #[error("the .p12 passphrase contains a control character")]
    ControlCharacter,
    #[error("could not read the device certificate or key")]
    Material,
    #[error("could not write the .p12 package: {0}")]
    Encode(String),
    #[error("the operating system's random source failed: {0}")]
    Random(String),
}

/// Check a person's chosen passphrase before anything is issued or exported.
pub fn check_password(password: &str) -> Result<(), Pkcs12Error> {
    let chars = password.chars().count();
    if chars == 0 {
        return Err(Pkcs12Error::EmptyPassword);
    }
    if password.chars().any(char::is_control) {
        return Err(Pkcs12Error::ControlCharacter);
    }
    if chars < MIN_PASSWORD_CHARS {
        return Err(Pkcs12Error::ShortPassword);
    }
    if chars > MAX_PASSWORD_CHARS {
        return Err(Pkcs12Error::LongPassword);
    }
    Ok(())
}

/// A fresh passphrase from the operating system's random source: six groups of four lowercase
/// base32 characters joined by `-` (120 bits), easy to read aloud and to type on a phone.
pub fn generate_passphrase() -> Result<hotsheet_sync::secret::SecretString, Pkcs12Error> {
    let mut random = [0u8; PASSPHRASE_GROUP * PASSPHRASE_GROUPS];
    getrandom::fill(&mut random).map_err(|error| Pkcs12Error::Random(error.to_string()))?;
    let mut out = String::with_capacity(random.len() + PASSPHRASE_GROUPS - 1);
    for (index, byte) in random.iter().enumerate() {
        if index > 0 && index % PASSPHRASE_GROUP == 0 {
            out.push('-');
        }
        // 256 is a multiple of 32, so the low five bits are uniform.
        out.push(PASSPHRASE_ALPHABET[usize::from(byte & 0x1f)] as char);
    }
    random.fill(0);
    Ok(out.into())
}

/// The `.p12` file name for a device: `<name>.p12`, or `<name>-renewal.p12` for a renewal.
pub fn p12_file_name(name: &str, renewal: bool) -> String {
    if renewal {
        format!("{name}-renewal.p12")
    } else {
        format!("{name}.p12")
    }
}

/// Package `device` (leaf, private key and project CA) as a PKCS#12 archive protected by
/// `password`, which must pass [`check_password`]. The device name is the key's friendly name.
pub fn package_device(device: &DeviceCert, password: &str) -> Result<Vec<u8>, Pkcs12Error> {
    check_password(password)?;
    let leaf_der = crate::pem_to_der(&device.cert_pem).ok_or(Pkcs12Error::Material)?;
    let ca_der = crate::pem_to_der(&device.ca_pem).ok_or(Pkcs12Error::Material)?;
    let key_der = rcgen::KeyPair::from_pem(device.key_pem.expose())
        .map_err(|_| Pkcs12Error::Material)?
        .serialize_der();
    let leaf = Certificate::from_der(&leaf_der).map_err(|_| Pkcs12Error::Material)?;
    let ca = Certificate::from_der(&ca_der).map_err(|_| Pkcs12Error::Material)?;
    // The local key id pairs the key bag with its certificate; importers only compare it.
    let local_key_id = &Sha256::digest(&leaf_der)[..20];
    let mut store = KeyStore::new();
    store.add_entry(
        &device.name,
        KeyStoreEntry::PrivateKeyChain(p12_keystore::PrivateKeyChain::new(
            &key_der,
            local_key_id,
            [leaf, ca],
        )),
    );
    store
        .writer(password)
        .encryption_algorithm(EncryptionAlgorithm::PbeWithShaAnd3KeyTripleDesCbc)
        .encryption_iterations(ITERATIONS)
        .mac_algorithm(MacAlgorithm::HmacSha1)
        .mac_iterations(ITERATIONS)
        .write()
        .map_err(|error| Pkcs12Error::Encode(error.to_string()))
}

#[cfg(test)]
mod tests;
