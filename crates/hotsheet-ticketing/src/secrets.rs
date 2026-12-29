//! Global secret registry backed by machine-local encrypted storage.
//!
//! The machine home's `keys.json` records only provider metadata. Provider
//! secret values are AES-256-GCM envelopes under `machine-secrets/`, with keys
//! derived from a master held by the native credential store. Legacy per-account
//! native items can be migrated when no envelope exists. Ordinary provider-key
//! reads honor an explicit environment override before consulting storage.

use std::collections::BTreeMap;
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::{
    io::Write,
    process::{Command, Stdio},
};

use serde::{Deserialize, Serialize};

use crate::settings::{Settings, SettingsError};

mod keychain_access;
mod machine_secrets;
pub mod native_inventory;
#[cfg(all(feature = "test-credentials", debug_assertions))]
mod test_credentials;

pub use keychain_access::{KeychainAccessObserver, KeychainAccessOutcome, observe_keychain_access};

#[doc(hidden)]
pub fn test_credentials_available() -> bool {
    cfg!(all(feature = "test-credentials", debug_assertions))
}

/// HS2-SFVWN5: explicit fixture activation; environment variables cannot enable it.
#[doc(hidden)]
pub fn enable_test_credentials() -> Result<(), SecretError> {
    #[cfg(all(feature = "test-credentials", debug_assertions))]
    {
        test_credentials::enable();
        Ok(())
    }
    #[cfg(not(all(feature = "test-credentials", debug_assertions)))]
    Err(SecretError::Unavailable(
        "fixture credentials require a debug build with hotsheet-aitools/test-permission-vault"
            .into(),
    ))
}

const SERVICE: &str = "com.smalltale.hotsheet2";

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error(
        "Credential operation may have completed, but metadata could not be confirmed; run `hotsheet key recover <name>` for this key before using or changing it again"
    )]
    MetadataCommitIncomplete,
    /// HS2-67SP63: an earlier change's outcome is unknown, so the stored value is fenced
    /// and a further change is a conflict until explicit recovery.
    #[error(
        "an earlier change to key '{0}' did not finish; run `hotsheet key recover {0}` before using or changing it"
    )]
    RecoveryRequired(String),
    /// HS2-67SP63: recovering an unfinished replacement needs the value entered again.
    #[error(
        "recovering key '{0}' needs the key entered again (`hotsheet key recover {0} --reenter`) or removed (`--delete`)"
    )]
    RecoverySecretRequired(String),
    #[error("invalid provider id '{0}' (use letters, digits, '.', '_' or '-')")]
    InvalidProvider(String),
    #[error("OS credential store unavailable: {0}")]
    Unavailable(String),
    #[error("credential store operation failed: {0}")]
    Backend(String),
    #[error("no API key registered for '{0}'")]
    NotFound(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("parsing {path}: {source}")]
    Parse {
        path: String,
        source: serde_json::Error,
    },
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error("setting '{0}' is not a secret reference (expected {{\"secret\":\"provider\"}})")]
    InvalidReference(String),
}

/// Injectable port so core logic and CLI behavior can be tested without a real keychain.
pub trait SecretStore {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError>;
    fn get(&self, account: &str) -> Result<Option<String>, SecretError>;
    fn delete(&self, account: &str) -> Result<bool, SecretError>;

    /// HS2-67SP63: `set`, with a failure saying whether the backend proved it changed
    /// nothing. The default is conservative: every failure leaves the outcome unknown.
    fn set_change(&self, account: &str, secret: &str) -> Result<(), ChangeFailure> {
        self.set(account, secret).map_err(ChangeFailure::unknown)
    }

    /// HS2-67SP63: `delete`, with the same failure classification as [`Self::set_change`].
    fn delete_change(&self, account: &str) -> Result<bool, ChangeFailure> {
        self.delete(account).map_err(ChangeFailure::unknown)
    }
}

/// HS2-67SP63: a failed backend change and whether it provably left the value unchanged.
#[derive(Debug)]
pub struct ChangeFailure {
    pub error: SecretError,
    /// True only when the backend failed before any value-changing effect.
    pub unchanged: bool,
}

impl ChangeFailure {
    pub fn unknown(error: SecretError) -> Self {
        Self {
            error,
            unchanged: false,
        }
    }
    pub fn unchanged(error: SecretError) -> Self {
        Self {
            error,
            unchanged: true,
        }
    }
}

/// HS2-67SP63: how an explicit recovery resolves an account's unfinished change.
#[derive(Clone, Copy)]
pub enum KeyRecovery<'a> {
    /// Use the recorded outcome when it is provable; otherwise remove an unfinished
    /// deletion again, and refuse an unfinished replacement with `RecoverySecretRequired`.
    Recorded,
    /// Store this re-entered value as a fresh change. The value is never persisted
    /// anywhere except the secret backend.
    Reenter(&'a str),
    /// Remove the key, whatever the unfinished change was.
    Delete,
}

/// HS2-67SP63: what an explicit recovery did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRecoveryOutcome {
    /// No change was unfinished; nothing was written.
    NothingPending,
    /// The unfinished change had already published; the fence was lifted without writes.
    AlreadyPublished,
    /// The resolution was applied and published.
    Recovered,
}

/// Machine-local encrypted backend with its master key in the native credential store.
pub struct OsKeychain;

/// The same native master/envelopes, with an explicit machine home rather than process globals.
pub struct ScopedOsKeychain {
    home: PathBuf,
}

#[cfg(test)]
#[path = "secrets/scope_tests.rs"]
mod scope_tests;

impl SecretStore for ScopedOsKeychain {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        self.set_change(account, secret)
            .map_err(|failure| failure.error)
    }
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        machine_secrets::with_machine_store_at(self.home.clone(), |store| store.get(account))
    }
    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        self.delete_change(account).map_err(|failure| failure.error)
    }
    fn set_change(&self, account: &str, secret: &str) -> Result<(), ChangeFailure> {
        machine_secrets::with_machine_store_at(self.home.clone(), |store| {
            Ok(store.set_change(account, secret))
        })
        .map_err(ChangeFailure::unchanged)?
    }
    fn delete_change(&self, account: &str) -> Result<bool, ChangeFailure> {
        machine_secrets::with_machine_store_at(self.home.clone(), |store| {
            Ok(store.delete_change(account))
        })
        .map_err(ChangeFailure::unchanged)?
    }
}

impl SecretStore for OsKeychain {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        self.set_change(account, secret)
            .map_err(|failure| failure.error)
    }

    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        machine_secrets::with_machine_store(|store| store.get(account))
    }

    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        self.delete_change(account).map_err(|failure| failure.error)
    }

    fn set_change(&self, account: &str, secret: &str) -> Result<(), ChangeFailure> {
        machine_secrets::with_machine_store(|store| Ok(store.set_change(account, secret)))
            .map_err(ChangeFailure::unchanged)?
    }

    fn delete_change(&self, account: &str) -> Result<bool, ChangeFailure> {
        machine_secrets::with_machine_store(|store| Ok(store.delete_change(account)))
            .map_err(ChangeFailure::unchanged)?
    }
}

impl OsKeychain {
    /// HS2-1Y45MZ: remote registry adapters must honor their injected machine home.
    pub fn at(home: impl Into<PathBuf>) -> ScopedOsKeychain {
        ScopedOsKeychain { home: home.into() }
    }
    /// Explicit backup of the machine master. The caller must handle the returned
    /// value as a secret; normal settings and diagnostics never include it.
    pub fn export_machine_master(&self) -> Result<String, SecretError> {
        machine_secrets::with_machine_store(|store| store.export_master())
    }

    /// Restore a backed-up master only after it authenticates an existing envelope.
    pub fn restore_machine_master(&self, encoded: &str) -> Result<(), SecretError> {
        machine_secrets::with_machine_store(|store| store.restore_master(encoded))
    }

    /// Re-encrypt every machine secret under a new native master. A recovery wrap
    /// permits resuming safely if the process stops between the native write and
    /// the last envelope update.
    pub fn rotate_machine_master(&self) -> Result<(), SecretError> {
        machine_secrets::with_machine_store(|store| store.rotate_master())
    }

    pub fn resume_machine_master_rotation(&self) -> Result<bool, SecretError> {
        machine_secrets::with_machine_store(|store| store.resume_rotation())
    }

    /// Delete migrated per-account native items only after checking a backup of
    /// the current master and authenticating every encrypted envelope.
    pub fn cleanup_legacy_machine_items(&self, encoded_backup: &str) -> Result<usize, SecretError> {
        machine_secrets::with_machine_store(|store| store.cleanup_legacy(encoded_backup))
    }
}

/// The old per-account native adapter remains available only to the migration layer.
struct NativeKeychain;

impl SecretStore for NativeKeychain {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        #[cfg(all(feature = "test-credentials", debug_assertions))]
        if test_credentials::enabled() {
            return test_credentials::set(account, secret);
        }
        if cfg!(test) {
            return Err(native_unit_test_refusal());
        }
        if native_secrets_denied() {
            return Err(native_secrets_denied_refusal());
        }
        platform_set(account, secret)
    }

    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        #[cfg(all(feature = "test-credentials", debug_assertions))]
        if test_credentials::enabled() {
            return test_credentials::get(account);
        }
        if cfg!(test) {
            return Err(native_unit_test_refusal());
        }
        if native_secrets_denied() {
            return Err(native_secrets_denied_refusal());
        }
        platform_get(account)
    }

    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        #[cfg(all(feature = "test-credentials", debug_assertions))]
        if test_credentials::enabled() {
            return test_credentials::delete(account);
        }
        if cfg!(test) {
            return Err(native_unit_test_refusal());
        }
        if native_secrets_denied() {
            return Err(native_secrets_denied_refusal());
        }
        platform_delete(account)
    }
}

/// HS2-R7Y4H0: list this app's native credential-store items by metadata only. The
/// same guards as [`NativeKeychain`] apply, so no test process can reach the OS store,
/// and synthetic fixture credentials have no native items to list.
pub fn native_inventory() -> Result<Vec<native_inventory::NativeItem>, SecretError> {
    native_maintenance_allowed()?;
    let home = crate::machine_home::hotsheet_home();
    let mut accounts = platform_list_accounts()?;
    accounts.sort();
    accounts.dedup();
    Ok(accounts
        .into_iter()
        .map(|account| native_inventory::NativeItem::describe(account, &home))
        .collect())
}

/// HS2-R7Y4H0: delete one native item of a prunable family. The deletion never reads
/// the value; other families are refused so the machine master and live legacy keys stay.
pub fn prune_native_item(account: &str) -> Result<bool, SecretError> {
    native_maintenance_allowed()?;
    let family = native_inventory::NativeItemFamily::classify(account);
    if !native_inventory::prunable(family) {
        return Err(SecretError::Backend(format!(
            "HS2-R7Y4H0: refusing to prune a {} item",
            family.label()
        )));
    }
    platform_delete(account)
}

fn native_maintenance_allowed() -> Result<(), SecretError> {
    #[cfg(all(feature = "test-credentials", debug_assertions))]
    if test_credentials::enabled() {
        return Err(SecretError::Unavailable(
            "HS2-R7Y4H0: synthetic fixture credentials have no native items to list or prune"
                .into(),
        ));
    }
    if cfg!(test) {
        return Err(native_unit_test_refusal());
    }
    if native_secrets_denied() {
        return Err(native_secrets_denied_refusal());
    }
    Ok(())
}

fn native_unit_test_refusal() -> SecretError {
    SecretError::Unavailable("HS2-SFVWN5: unit tests must inject synthetic credentials; native adapter tests are explicit opt-in".into())
}

/// HS2-XTQHPK: the test environment's kill switch for the OS keychain. Every process cargo,
/// Playwright, or Vitest launches sets it, so a spawned binary can never raise a keychain
/// prompt. It only restricts: it never enables fixture credentials (HS2-SFVWN5).
pub const NATIVE_SECRETS_ENV: &str = "HOTSHEET_NATIVE_SECRETS";

fn native_secrets_denied() -> bool {
    native_secrets_denied_by(std::env::var_os(NATIVE_SECRETS_ENV).as_deref())
}

fn native_secrets_denied_by(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|value| value == "deny")
}

fn native_secrets_denied_refusal() -> SecretError {
    SecretError::Unavailable(format!(
        "HS2-XTQHPK: {NATIVE_SECRETS_ENV}=deny refuses the OS keychain in test processes; pass --test-fixture-credentials or inject a synthetic store"
    ))
}

#[cfg(target_os = "macos")]
const KEYCHAIN_ITEM_NOT_FOUND: i32 = -25300;

#[cfg(target_os = "macos")]
fn keychain_access<T>(
    operation: impl FnOnce() -> security_framework::base::Result<T>,
) -> security_framework::base::Result<T> {
    const AUTH_FAILED: i32 = -25293;
    const USER_CANCELED: i32 = -128;
    use KeychainAccessOutcome::{Answered, Denied, Unavailable};

    keychain_access::observe_native_keychain_access(|| {
        let result = operation();
        let outcome = match result.as_ref().err().map(|error| error.code()) {
            None | Some(KEYCHAIN_ITEM_NOT_FOUND) => Answered,
            Some(AUTH_FAILED | USER_CANCELED) => Denied,
            Some(_) => Unavailable,
        };
        (result, outcome)
    })
}

#[cfg(target_os = "macos")]
fn platform_set(account: &str, secret: &str) -> Result<(), SecretError> {
    keychain_access(|| {
        security_framework::passwords::set_generic_password(SERVICE, account, secret.as_bytes())
    })
    .map_err(|error| SecretError::Backend(error.to_string()))
}

#[cfg(target_os = "macos")]
fn platform_get(account: &str) -> Result<Option<String>, SecretError> {
    match keychain_access(|| security_framework::passwords::get_generic_password(SERVICE, account))
    {
        Ok(secret) => String::from_utf8(secret)
            .map(Some)
            .map_err(|error| SecretError::Backend(error.to_string())),
        Err(error) if error.code() == KEYCHAIN_ITEM_NOT_FOUND => Ok(None),
        Err(error) => Err(SecretError::Backend(error.to_string())),
    }
}

#[cfg(target_os = "macos")]
fn platform_delete(account: &str) -> Result<bool, SecretError> {
    match keychain_access(|| {
        security_framework::passwords::delete_generic_password(SERVICE, account)
    }) {
        Ok(()) => Ok(true),
        Err(error) if error.code() == KEYCHAIN_ITEM_NOT_FOUND => Ok(false),
        Err(error) => Err(SecretError::Backend(error.to_string())),
    }
}

/// Attribute-only search: `load_data` stays false, so no value is returned and macOS has
/// no reason to ask for item access.
#[cfg(target_os = "macos")]
fn platform_list_accounts() -> Result<Vec<String>, SecretError> {
    use security_framework::item::{ItemClass, ItemSearchOptions, Limit};

    match keychain_access(|| {
        ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .load_attributes(true)
            .load_data(false)
            .limit(Limit::All)
            .search()
    }) {
        Ok(results) => Ok(results
            .iter()
            .filter_map(|result| result.simplify_dict())
            .filter_map(|mut attributes| attributes.remove("acct"))
            .collect()),
        Err(error) if error.code() == KEYCHAIN_ITEM_NOT_FOUND => Ok(Vec::new()),
        Err(error) => Err(SecretError::Backend(error.to_string())),
    }
}

/// Linux `secret-tool search` prints values and Windows `CredEnumerateW` returns them, so
/// neither can list metadata only; `docs/04-core-server-cli.md` gives manual steps.
#[cfg(not(target_os = "macos"))]
fn platform_list_accounts() -> Result<Vec<String>, SecretError> {
    Err(SecretError::Unavailable(
        "HS2-R7Y4H0: a metadata-only listing is available on macOS only; on Windows run `cmdkey /list:com.smalltale.hotsheet2*`, on Linux inspect the `com.smalltale.hotsheet2` service in your keyring manager".into(),
    ))
}

#[cfg(target_os = "linux")]
fn platform_set(account: &str, secret: &str) -> Result<(), SecretError> {
    let mut child = Command::new("secret-tool")
        .args([
            "store",
            "--label",
            "Hot Sheet 2",
            "service",
            SERVICE,
            "account",
            account,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| SecretError::Unavailable(e.to_string()))?;
    child
        .stdin
        .take()
        .expect("piped")
        .write_all(secret.as_bytes())?;
    status(child.wait_with_output()?)
}

#[cfg(target_os = "linux")]
fn platform_get(account: &str) -> Result<Option<String>, SecretError> {
    let output = Command::new("secret-tool")
        .args(["lookup", "service", SERVICE, "account", account])
        .output()
        .map_err(|e| SecretError::Unavailable(e.to_string()))?;
    Ok(output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string()
    }))
}

#[cfg(target_os = "linux")]
fn platform_delete(account: &str) -> Result<bool, SecretError> {
    Command::new("secret-tool")
        .args(["clear", "service", SERVICE, "account", account])
        .output()
        .map(|output| output.status.success())
        .map_err(|e| SecretError::Unavailable(e.to_string()))
}

#[cfg(target_os = "windows")]
fn platform_set(account: &str, secret: &str) -> Result<(), SecretError> {
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
    };

    let mut target = windows_target(account);
    let mut username = windows_wide(account);
    let blob_size = u32::try_from(secret.len())
        .map_err(|_| SecretError::Backend("credential is too large for Windows".into()))?;
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: blob_size,
        CredentialBlob: secret.as_ptr().cast_mut(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: username.as_mut_ptr(),
        ..Default::default()
    };

    if unsafe { CredWriteW(&credential, 0) } == 0 {
        Err(windows_backend_error("writing credential"))
    } else {
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn platform_get(account: &str) -> Result<Option<String>, SecretError> {
    use std::{ptr, slice};
    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::{
        CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
    };

    let target = windows_target(account);
    let mut raw: *mut CREDENTIALW = ptr::null_mut();
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
        let error = std::io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            Ok(None)
        } else {
            Err(SecretError::Backend(format!("reading credential: {error}")))
        };
    }

    // CredReadW owns the returned allocation. Copy the blob before releasing it so every
    // conversion path frees the native credential exactly once.
    let bytes = unsafe {
        let credential = &*raw;
        let bytes = slice::from_raw_parts(
            credential.CredentialBlob.cast_const(),
            credential.CredentialBlobSize as usize,
        )
        .to_vec();
        CredFree(raw.cast());
        bytes
    };
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| SecretError::Backend(format!("credential is not valid UTF-8: {error}")))
}

#[cfg(target_os = "windows")]
fn platform_delete(account: &str) -> Result<bool, SecretError> {
    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};

    let target = windows_target(account);
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
        Ok(false)
    } else {
        Err(SecretError::Backend(format!(
            "deleting credential: {error}"
        )))
    }
}

#[cfg(target_os = "windows")]
fn windows_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
fn windows_target(account: &str) -> Vec<u16> {
    windows_wide(&format!("{SERVICE}/{account}"))
}

#[cfg(target_os = "windows")]
fn windows_backend_error(operation: &str) -> SecretError {
    SecretError::Backend(format!("{operation}: {}", std::io::Error::last_os_error()))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_set(_: &str, _: &str) -> Result<(), SecretError> {
    Err(unsupported_platform())
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_get(_: &str) -> Result<Option<String>, SecretError> {
    Err(unsupported_platform())
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_delete(_: &str) -> Result<bool, SecretError> {
    Err(unsupported_platform())
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn unsupported_platform() -> SecretError {
    SecretError::Unavailable("this platform has no implemented credential-store adapter".into())
}

#[cfg(target_os = "linux")]
fn status(output: std::process::Output) -> Result<(), SecretError> {
    if output.status.success() {
        Ok(())
    } else {
        Err(SecretError::Backend(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyMetadata {
    pub provider: String,
    pub env: String,
    /// The non-secret web origin a sign-in authenticates against (for example
    /// `https://github.example.com` for a GitHub Enterprise sign-in), so an account no source
    /// uses yet can still report its host without reading the keychain (HS2-16MYXN). Absent
    /// for plain keys and for sign-ins recorded before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    /// Non-secret account login learned during provider sign-in. Older entries may omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
}

/// Global provider registry. The registry file contains names and non-secret labels, never values.
pub struct KeyRegistry<S> {
    root: PathBuf,
    store: S,
}

#[derive(Clone, Copy)]
enum Change<'a> {
    Set(&'a str),
    Delete,
}

impl Change<'_> {
    fn kind(self) -> metadata::PendingKind {
        match self {
            Self::Set(_) => metadata::PendingKind::Set,
            Self::Delete => metadata::PendingKind::Delete,
        }
    }
}

mod metadata;
mod metadata_owner;
pub use metadata::{KeyMetadataCacheObservation, key_metadata_cache_observation};

impl<S: SecretStore> KeyRegistry<S> {
    pub fn new(root: impl Into<PathBuf>, store: S) -> Self {
        Self {
            root: root.into(),
            store,
        }
    }

    pub fn set(&self, provider: &str, secret: &str) -> Result<(), SecretError> {
        self.change(provider, Change::Set(secret)).map(|_| ())
    }

    /// One account transaction: account lock, its pending record, metadata preflight,
    /// then `run`.
    fn transaction<T>(
        &self,
        provider: &str,
        run: impl FnOnce(
            &metadata_owner::Owner,
            &metadata_owner::Account<'_>,
            metadata_owner::Pending,
            &dyn Fn() -> Result<metadata::StoredMetadata, SecretError>,
        ) -> Result<T, SecretError>,
    ) -> Result<T, SecretError> {
        validate(provider)?;
        let owner = metadata_owner::Owner::prepare(&self.root)?;
        let account = owner.account(provider)?;
        let pending = owner.pending(&account)?;
        let preflight = || {
            let map = owner.preflight()?;
            account.check()?;
            Ok(map)
        };
        run(&owner, &account, pending, &preflight)
    }

    fn change(&self, provider: &str, change: Change<'_>) -> Result<bool, SecretError> {
        self.transaction(provider, |owner, account, pending, preflight| {
            // HS2-67SP63: an unfinished earlier change is a typed conflict before any
            // backend call; only explicit recovery may replace its record.
            if pending.exists() {
                return Err(SecretError::RecoveryRequired(provider.into()));
            }
            self.apply(owner, account, &preflight()?, provider, change)
        })
    }

    /// HS2-67SP63: fence, backend change, metadata publication, then unfence. The fence is
    /// lifted only after observed publication or a backend failure that proves no effect.
    fn apply(
        &self,
        owner: &metadata_owner::Owner,
        account: &metadata_owner::Account<'_>,
        map: &metadata::StoredMetadata,
        provider: &str,
        change: Change<'_>,
    ) -> Result<bool, SecretError> {
        let generation = match change {
            Change::Set(_) => metadata::Generation::fresh(),
            Change::Delete => metadata::Generation::default(),
        };
        let record = metadata::PendingOperation::new(
            provider,
            change.kind(),
            &generation,
            map.contains_key(provider),
        );
        if let Err(error) = owner.write_pending(account, &record) {
            // Nothing reached the backend. Best effort: a record left behind stays a fence.
            let _ = owner.clear_pending(account);
            return Err(error);
        }
        let changed = match change {
            Change::Set(secret) => self.store.set_change(provider, secret).map(|()| false),
            Change::Delete => self.store.delete_change(provider),
        };
        let changed = match changed {
            Ok(changed) => changed,
            Err(failure) if failure.unchanged => {
                owner
                    .clear_pending(account)
                    .map_err(|_| SecretError::MetadataCommitIncomplete)?;
                return Err(failure.error);
            }
            Err(_) => return Err(SecretError::MetadataCommitIncomplete),
        };
        // HS2-HWC0FS: no metadata lock spans native work. Merge the latest labels,
        // not a preflight snapshot; never destroy a value on partial failure.
        let recorded = account
            .check()
            .and_then(|()| {
                owner.update(account, |map| match change {
                    Change::Set(_) => {
                        let old = map.get(provider);
                        let site = old.and_then(|entry| entry.metadata.site.clone());
                        let identity = old.and_then(|entry| entry.metadata.identity.clone());
                        map.insert(
                            provider.into(),
                            metadata::StoredKeyMetadata {
                                metadata: KeyMetadata {
                                    provider: provider.into(),
                                    env: env_name(provider),
                                    site,
                                    identity,
                                },
                                credential_generation: generation.clone(),
                            },
                        );
                        Ok((false, true))
                    }
                    Change::Delete => Ok((map.remove(provider).is_some(), true)),
                })
            })
            .and_then(|recorded| owner.clear_pending(account).map(|()| recorded))
            .map_err(|_| SecretError::MetadataCommitIncomplete)?;
        Ok(changed || recorded)
    }

    /// HS2-67SP63: the explicit recovery step for an account whose earlier change did not
    /// finish. Repeating it after success is a no-op. It never persists secret material.
    pub fn recover(
        &self,
        provider: &str,
        resolution: KeyRecovery<'_>,
    ) -> Result<KeyRecoveryOutcome, SecretError> {
        self.transaction(provider, |owner, account, pending, preflight| {
            if !pending.exists() {
                return Ok(KeyRecoveryOutcome::NothingPending);
            }
            let map = preflight()?;
            let recorded = match &pending {
                metadata_owner::Pending::Recorded(record) if record.account == provider => {
                    Some(record)
                }
                _ => None,
            };
            let change = match resolution {
                KeyRecovery::Reenter(secret) => Change::Set(secret),
                KeyRecovery::Delete => Change::Delete,
                KeyRecovery::Recorded => {
                    if recorded.is_some_and(|record| record.published_in(&map)) {
                        owner.clear_pending(account)?;
                        return Ok(KeyRecoveryOutcome::AlreadyPublished);
                    }
                    match recorded.map(|record| record.operation) {
                        Some(metadata::PendingKind::Delete) => Change::Delete,
                        _ => return Err(SecretError::RecoverySecretRequired(provider.into())),
                    }
                }
            };
            self.apply(owner, account, &map, provider, change)?;
            Ok(KeyRecoveryOutcome::Recovered)
        })
    }

    /// HS2-67SP63: whether an earlier change to this key is awaiting explicit recovery.
    pub fn recovery_required(&self, provider: &str) -> Result<bool, SecretError> {
        validate(provider)?;
        metadata::recovery_required(&self.root, provider)
    }

    /// Record the non-secret web origin a registered credential signs in to (HS2-16MYXN).
    /// Idempotent; refused for a name the registry does not know.
    pub fn record_site(&self, provider: &str, site: &str) -> Result<(), SecretError> {
        validate(provider)?;
        let site = site.trim().trim_end_matches('/');
        let owner = metadata_owner::Owner::prepare(&self.root)?;
        let account = owner.account(provider)?;
        account.check()?;
        owner.update(&account, |map| {
            let entry = map
                .get_mut(provider)
                .ok_or_else(|| SecretError::NotFound(provider.into()))?;
            let changed = entry.metadata.site.as_deref() != Some(site);
            if changed {
                entry.metadata.site = Some(site.to_owned());
            }
            Ok(((), changed))
        })
    }

    /// Record the public login associated with a managed provider sign-in.
    pub fn record_identity(&self, provider: &str, identity: &str) -> Result<(), SecretError> {
        validate(provider)?;
        let identity = identity.trim();
        if identity.is_empty() {
            return Ok(());
        }
        let owner = metadata_owner::Owner::prepare(&self.root)?;
        let account = owner.account(provider)?;
        account.check()?;
        owner.update(&account, |map| {
            let entry = map
                .get_mut(provider)
                .ok_or_else(|| SecretError::NotFound(provider.into()))?;
            let changed = entry.metadata.identity.as_deref() != Some(identity);
            if changed {
                entry.metadata.identity = Some(identity.to_owned());
            }
            Ok(((), changed))
        })
    }

    pub fn get(&self, provider: &str) -> Result<String, SecretError> {
        validate(provider)?;
        let env = env_name(provider);
        if let Ok(secret) = std::env::var(&env) {
            return Ok(secret);
        }
        self.get_stored(provider)
    }

    /// Read an exact stored reference without environment alias normalization.
    /// Package-bound credentials use this path to keep separate names distinct.
    pub fn get_exact(&self, provider: &str) -> Result<String, SecretError> {
        validate(provider)?;
        self.get_stored(provider)
    }

    fn get_stored(&self, provider: &str) -> Result<String, SecretError> {
        // HS2-67SP63: a fenced account's stored value is never served, and a read that
        // overlaps a newly published fence is discarded.
        let fenced = || -> Result<(), SecretError> {
            if metadata::recovery_required(&self.root, provider)? {
                Err(SecretError::RecoveryRequired(provider.into()))
            } else {
                Ok(())
            }
        };
        fenced()?;
        let read = self.store.get(provider);
        fenced()?;
        let unavailable = match read {
            Ok(Some(secret)) => return Ok(secret),
            Ok(None) => None,
            Err(error @ SecretError::Unavailable(_)) => Some(error),
            Err(error) => return Err(error),
        };
        match unavailable {
            Some(error) => Err(error),
            None => Err(SecretError::NotFound(provider.into())),
        }
    }

    pub fn delete(&self, provider: &str) -> Result<bool, SecretError> {
        self.change(provider, Change::Delete)
    }

    pub fn list(&self) -> Result<Vec<KeyMetadata>, SecretError> {
        Ok(self.metadata()?.into_values().collect())
    }

    fn path(&self) -> PathBuf {
        self.root.join("keys.json")
    }

    fn metadata(&self) -> Result<BTreeMap<String, KeyMetadata>, SecretError> {
        let path = self.path();
        match std::fs::read_to_string(&path) {
            Ok(text) => metadata::decode(text.as_bytes())
                .map(|map| {
                    map.into_iter()
                        .map(|(key, entry)| (key, entry.metadata))
                        .collect()
                })
                .map_err(|source| SecretError::Parse {
                    path: path.display().to_string(),
                    source,
                }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e.into()),
        }
    }
}

pub fn env_name(provider: &str) -> String {
    format!(
        "HOTSHEET_API_KEY_{}",
        provider
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            })
            .collect::<String>()
    )
}

/// Resolve a settings key through the registry without ever placing its value in settings.
/// Settings carry only `{ "secret": "provider-id" }`; missing settings return `None`.
pub fn resolve_setting_secret<S: SecretStore>(
    settings: &Settings,
    key: &str,
    registry: &KeyRegistry<S>,
) -> Result<Option<String>, SecretError> {
    let Some(value) = settings.get_effective(key)? else {
        return Ok(None);
    };
    let Some(provider) = value.get("secret").and_then(serde_json::Value::as_str) else {
        return Err(SecretError::InvalidReference(key.into()));
    };
    registry.get(provider).map(Some)
}

fn validate(provider: &str) -> Result<(), SecretError> {
    if provider.is_empty()
        || !provider
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        Err(SecretError::InvalidProvider(provider.into()))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_xtqhpk_only_an_explicit_deny_value_refuses_the_os_keychain() {
        use std::ffi::OsStr;
        assert!(native_secrets_denied_by(Some(OsStr::new("deny"))));
        assert!(!native_secrets_denied_by(None));
        assert!(!native_secrets_denied_by(Some(OsStr::new(""))));
        assert!(!native_secrets_denied_by(Some(OsStr::new("allow"))));
        let message = native_secrets_denied_refusal().to_string();
        assert!(message.contains("HS2-XTQHPK"));
        assert!(message.contains(NATIVE_SECRETS_ENV));
    }

    #[test]
    fn hs2_xtqhpk_cargo_test_processes_run_with_the_keychain_denied() {
        // `.cargo/config.toml` forces this for every process cargo or nextest launches.
        assert_eq!(
            std::env::var(NATIVE_SECRETS_ENV).as_deref(),
            Ok("deny"),
            "HS2-XTQHPK: .cargo/config.toml must force {NATIVE_SECRETS_ENV}=deny"
        );
        assert!(native_secrets_denied());
    }

    #[test]
    fn hs2_r7y4h0_native_inventory_and_prune_refuse_in_unit_tests() {
        assert!(
            native_inventory()
                .unwrap_err()
                .to_string()
                .contains("HS2-SFVWN5")
        );
        assert!(
            prune_native_item("permission-rules-v3-synthetic")
                .unwrap_err()
                .to_string()
                .contains("HS2-SFVWN5")
        );
    }

    #[test]
    fn hs2_sfvwn5_unit_native_port_refuses_without_touching_os_credentials() {
        assert!(
            NativeKeychain
                .get("synthetic-refusal")
                .unwrap_err()
                .to_string()
                .contains("HS2-SFVWN5")
        );
        assert!(
            NativeKeychain
                .set("synthetic-refusal", "synthetic-value")
                .is_err()
        );
        assert!(NativeKeychain.delete("synthetic-refusal").is_err());
    }

    #[cfg(all(feature = "test-credentials", debug_assertions))]
    #[test]
    fn hs2_sfvwn5_synthetic_native_port_bypasses_the_refusing_os_boundary() {
        if let Some(mode) = std::env::var_os("HS2_SYNTHETIC_NATIVE_CHILD") {
            enable_test_credentials().unwrap();
            if mode == "missing-home" {
                assert!(
                    NativeKeychain
                        .get("synthetic-roundtrip")
                        .unwrap_err()
                        .to_string()
                        .contains("explicit HOTSHEET_HOME")
                );
                return;
            }
            NativeKeychain
                .set("synthetic-roundtrip", "synthetic-value")
                .unwrap();
            assert_eq!(
                NativeKeychain
                    .get("synthetic-roundtrip")
                    .unwrap()
                    .as_deref(),
                Some("synthetic-value")
            );
            assert!(NativeKeychain.delete("synthetic-roundtrip").unwrap());
            assert_eq!(NativeKeychain.get("synthetic-roundtrip").unwrap(), None);
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "secrets::tests::hs2_sfvwn5_synthetic_native_port_bypasses_the_refusing_os_boundary"])
            .env("HS2_SYNTHETIC_NATIVE_CHILD", "1")
            .env("HOTSHEET_HOME", home.path())
            .output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        assert!(home.path().join("test-native-credentials").is_dir());
        let failed = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "secrets::tests::hs2_sfvwn5_synthetic_native_port_bypasses_the_refusing_os_boundary"])
            .env("HS2_SYNTHETIC_NATIVE_CHILD", "missing-home")
            .env_remove("HOTSHEET_HOME")
            .output().unwrap();
        assert!(
            failed.status.success(),
            "{}",
            String::from_utf8_lossy(&failed.stderr)
        );
        assert!(String::from_utf8_lossy(&failed.stdout).contains("1 passed"));
    }
    use std::cell::RefCell;

    #[derive(Default)]
    struct Memory(RefCell<BTreeMap<String, String>>);
    impl SecretStore for Memory {
        fn set(&self, a: &str, s: &str) -> Result<(), SecretError> {
            self.0.borrow_mut().insert(a.into(), s.into());
            Ok(())
        }
        fn get(&self, a: &str) -> Result<Option<String>, SecretError> {
            Ok(self.0.borrow().get(a).cloned())
        }
        fn delete(&self, a: &str) -> Result<bool, SecretError> {
            Ok(self.0.borrow_mut().remove(a).is_some())
        }
    }

    #[test]
    fn registry_round_trip_stores_only_metadata_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let registry = KeyRegistry::new(dir.path(), Memory::default());
        registry.set("openai", "super-secret").unwrap();
        assert_eq!(registry.get("openai").unwrap(), "super-secret");
        let disk = std::fs::read_to_string(dir.path().join("keys.json")).unwrap();
        assert!(disk.contains("openai") && disk.contains("HOTSHEET_API_KEY_OPENAI"));
        assert!(!disk.contains("super-secret"));
        assert!(registry.delete("openai").unwrap());
        assert!(matches!(
            registry.get("openai"),
            Err(SecretError::NotFound(_))
        ));
    }

    #[test]
    fn recorded_site_and_identity_survive_a_value_replacement_and_older_files_parse() {
        let dir = tempfile::tempdir().unwrap();
        // A keys.json written before sites existed parses unchanged.
        std::fs::write(
            dir.path().join("keys.json"),
            r#"{"github-app-01a":{"provider":"github-app-01a","env":"HOTSHEET_API_KEY_GITHUB_APP_01A"}}"#,
        )
        .unwrap();
        let registry = KeyRegistry::new(dir.path(), Memory::default());
        assert_eq!(registry.list().unwrap()[0].site, None);
        assert_eq!(registry.list().unwrap()[0].identity, None);
        assert!(matches!(
            registry.record_site("missing", "https://github.com"),
            Err(SecretError::NotFound(_))
        ));
        registry.set("github-app-01a", "bundle-1").unwrap();
        registry
            .record_site("github-app-01a", "https://ghe.corp.test/")
            .unwrap();
        registry
            .record_identity("github-app-01a", " alice ")
            .unwrap();
        // Idempotent, and a token refresh (set) keeps the site.
        registry
            .record_site("github-app-01a", "https://ghe.corp.test")
            .unwrap();
        registry.set("github-app-01a", "bundle-2").unwrap();
        let listed = registry.list().unwrap();
        assert_eq!(listed[0].site.as_deref(), Some("https://ghe.corp.test"));
        assert_eq!(listed[0].identity.as_deref(), Some("alice"));
        let disk = std::fs::read_to_string(dir.path().join("keys.json")).unwrap();
        assert!(disk.contains(r#""site": "https://ghe.corp.test""#));
        assert!(disk.contains(r#""identity": "alice""#));
        assert!(!disk.contains("bundle-2"));
        // Deleting the credential drops its site with it.
        assert!(registry.delete("github-app-01a").unwrap());
        assert!(registry.list().unwrap().is_empty());
    }

    #[test]
    fn validates_provider_and_normalizes_environment_name() {
        assert_eq!(env_name("open-ai.v2"), "HOTSHEET_API_KEY_OPEN_AI_V2");
        assert!(validate("bad/provider").is_err());
    }

    #[test]
    fn settings_hold_only_a_reference_to_the_registry() {
        let dir = tempfile::tempdir().unwrap();
        let registry = KeyRegistry::new(dir.path().join("home"), Memory::default());
        registry.set("openai", "secret-value").unwrap();
        let settings = Settings::new(dir.path());
        settings
            .set(
                "tts.api_key",
                serde_json::json!({"secret":"openai"}),
                crate::settings::Scope::Shared,
            )
            .unwrap();
        assert_eq!(
            resolve_setting_secret(&settings, "tts.api_key", &registry).unwrap(),
            Some("secret-value".into())
        );
        let disk = std::fs::read_to_string(dir.path().join("hotsheet-settings.json")).unwrap();
        assert!(!disk.contains("secret-value"));
    }

    #[test]
    fn explicit_environment_fallback_works_when_keychain_is_unavailable() {
        struct Unavailable;
        impl SecretStore for Unavailable {
            fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
                Err(SecretError::Unavailable("offline".into()))
            }
            fn get(&self, _: &str) -> Result<Option<String>, SecretError> {
                Err(SecretError::Unavailable("offline".into()))
            }
            fn delete(&self, _: &str) -> Result<bool, SecretError> {
                Err(SecretError::Unavailable("offline".into()))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let registry = KeyRegistry::new(dir.path(), Unavailable);
        unsafe { std::env::set_var("HOTSHEET_API_KEY_TEST_ENV", "from-env") };
        assert_eq!(registry.get("test-env").unwrap(), "from-env");
        unsafe { std::env::remove_var("HOTSHEET_API_KEY_TEST_ENV") };
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "native: explicitly opt in on a disposable Windows credential store (HS2-SFVWN5)"]
    fn windows_credential_manager_round_trip() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let account = format!("hotsheet-test-{}-{nonce}", std::process::id());
        let secret = "native-windows-credential-secret";

        let _ = platform_delete(&account);
        platform_set(&account, secret).unwrap();
        assert_eq!(platform_get(&account).unwrap().as_deref(), Some(secret));
        assert!(platform_delete(&account).unwrap());
        assert_eq!(platform_get(&account).unwrap(), None);
        assert!(!platform_delete(&account).unwrap());
    }
}
