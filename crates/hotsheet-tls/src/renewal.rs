//! HS2-MSXYJN: certificate expiry, reminders and **device-pulled renewal** (docs/08 §8.2.2,
//! the maintainer's choice A).
//!
//! - Every recorded certificate's lifetime is read from its PEM, never from the key. A
//!   certificate enters its reminder days 45, 40, 35 and 30 days before it expires, then
//!   every day from 25 days before; for a 90-day device leaf these are exactly the paired
//!   session's days 45, 50, 55, 60 and 65–89 (HS2-4B0KSD).
//! - A device whose leaf still works asks for renewal over its own mTLS connection
//!   ([`request_renewal`]). The host approves ([`approve_renewal`], App Settings → Devices or
//!   `cert renew`): a fresh leaf is issued under the same name and with the same role, and the
//!   older leaf keeps working. The device collects the new leaf and key with its older leaf
//!   ([`fetch_renewal`]), and only that leaf receives them. The first handshake with the new
//!   leaf retires the older one ([`retire_if_renewed`]): it is revoked, its role dropped and
//!   the waiting key deleted. A lost answer can therefore be fetched again.
//! - A browser using an OS-installed certificate cannot store a renewal itself, so it collects
//!   it as a password-protected `.p12` instead ([`collect_renewal`], HS2-9RNVS5). That handover
//!   is one-time: it is recorded with the approval, a repeat is refused, and so is a later PEM
//!   fetch. A `.p12` is likewise refused once the key left by a PEM fetch or a host export.
//! - A device whose leaf already expired cannot authenticate, so the host exports the
//!   approved renewal instead ([`export_renewal`], `cert export` or App Settings → Devices →
//!   Download Renewal) and copies it by hand. The export is one-time (HS2-6GZ1XX): it is
//!   recorded with the approval, a second one is refused, and renewing again issues a fresh
//!   leaf and revokes the exported, unused one.
//!
//! `renewals.json` holds requests and approvals: names, fingerprints and times, no secret.
//! The approved key waits in `devices/<name>.renewal.key` with owner-only permissions.

use std::collections::BTreeMap;

use rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose};
use serde::{Deserialize, Serialize};

use crate::{
    DeviceAcl, DeviceCert, DeviceRole, Paths, SERVER_CERT_DAYS, TlsError, add_revoked,
    fingerprint_of_der, load_acl, load_revoked, pem_to_der, save_acl, sign_device, write_atomic,
};

const DAY: i64 = 24 * 60 * 60;

/// The days left before expiry on which a renewal reminder appears: 45, 40, 35 and 30, then
/// every day from 25 to 1. Day 0 is the expiry itself, which the expired state replaces.
pub const REMINDER_DAYS_LEFT: [i64; 29] = [
    45, 40, 35, 30, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5,
    4, 3, 2, 1,
];

/// The latest reminder reached at `now` for a certificate ending at `not_after`, as days
/// left (see [`REMINDER_DAYS_LEFT`]), or `None` before the first one and once expired.
pub fn reminder_days_left(not_after: i64, now: i64) -> Option<i64> {
    let left = not_after.saturating_sub(now);
    if left <= 0 {
        return None;
    }
    REMINDER_DAYS_LEFT
        .iter()
        .rev()
        .find(|days| left <= **days * DAY)
        .copied()
}

/// Where one certificate stands, most urgent first in [`CertificateInfo::state`]'s rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertificateState {
    /// Valid and outside its reminder days.
    Ok,
    /// Inside its reminder days (Renew Soon).
    Reminder,
    /// The device asked to be renewed and the host has not approved yet.
    RenewalRequested,
    /// Approved; the device collects the new leaf on its next connection.
    AwaitingDevice,
    /// Approved, but the device's older leaf expired, so it cannot collect the new one: the
    /// host exports it (`cert export`) and copies it to the device.
    ExportNeeded,
    /// Expired with no approved renewal.
    Expired,
    /// Revoked; listed by the CLI, left out of App Settings.
    Revoked,
}

/// One recorded device certificate as the host sees it. No key material.
#[derive(Debug, Clone, Serialize)]
pub struct CertificateInfo {
    pub name: String,
    pub fingerprint: String,
    /// Explicit ACL role; `None` while the store has no ACL (CA membership is read-write).
    pub role: Option<DeviceRole>,
    pub issued_at: i64,
    pub expires_at: i64,
    pub state: CertificateState,
    /// The latest reminder reached, as days left; `None` outside the reminder days.
    pub reminder_days_left: Option<i64>,
    pub renewal_requested_at: Option<i64>,
    /// When the host approved a renewal the device has not yet started using.
    pub renewal_approved_at: Option<i64>,
    /// HS2-6GZ1XX: when the host exported that renewal (one-time); the device then imports it.
    pub renewal_exported_at: Option<i64>,
}

/// The host's own (server) leaf.
#[derive(Debug, Clone, Serialize)]
pub struct HostCertificateInfo {
    pub fingerprint: String,
    pub issued_at: i64,
    pub expires_at: i64,
    /// `ok`, `reminder` or `expired`.
    pub state: CertificateState,
    pub reminder_days_left: Option<i64>,
}

/// What a device learns about its own certificate over its own mTLS connection.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceRenewalStatus {
    pub name: String,
    /// The presented leaf's lifetime.
    pub issued_at: i64,
    pub expires_at: i64,
    /// `ok`, `reminder`, `renewal_requested` or `awaiting_device`.
    pub state: CertificateState,
    pub reminder_days_left: Option<i64>,
    pub renewal_requested_at: Option<i64>,
    /// An approved renewal waits for this device: fetch it.
    pub ready: bool,
    /// HS2-9RNVS5: when this device collected the renewal as a one-time `.p12`; it then imports
    /// it, and nothing more waits for it.
    pub collected_at: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Renewals {
    #[serde(default)]
    devices: BTreeMap<String, Renewal>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Renewal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requested_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approved: Option<Approved>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Approved {
    approved_at: i64,
    /// The leaf the device still uses, and its end: only it may collect the new leaf.
    old_fingerprint: String,
    #[serde(default)]
    old_issued_at: i64,
    old_expires_at: i64,
    /// The approved leaf, recorded as `devices/<name>.crt`.
    new_fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delivered_at: Option<i64>,
    /// HS2-6GZ1XX: when the host exported the approved leaf and key; one export per approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exported_at: Option<i64>,
    /// HS2-9RNVS5: when the device collected the approved leaf and key as a one-time `.p12`
    /// over its own connection. No further handover follows, in any format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    collected_at: Option<i64>,
}

fn load(paths: &Paths) -> Result<Renewals, TlsError> {
    match std::fs::read_to_string(paths.renewals()) {
        Ok(json) => Ok(serde_json::from_str(&json)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Renewals::default()),
        Err(error) => Err(error.into()),
    }
}

fn save(paths: &Paths, renewals: &Renewals) -> Result<(), TlsError> {
    if renewals.devices.is_empty() {
        match std::fs::remove_file(paths.renewals()) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        }
    }
    std::fs::create_dir_all(&paths.dir)?;
    write_atomic(
        &paths.renewals(),
        &serde_json::to_string_pretty(renewals)?,
        true,
    )?;
    Ok(())
}

/// A recorded leaf: its fingerprint and lifetime, read from the PEM.
struct Leaf {
    fingerprint: String,
    issued_at: i64,
    expires_at: i64,
}

fn read_leaf(path: &std::path::Path) -> Result<Option<Leaf>, TlsError> {
    let pem = match std::fs::read_to_string(path) {
        Ok(pem) => pem,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok(Some(parse_leaf(&pem)?))
}

fn parse_leaf(pem: &str) -> Result<Leaf, TlsError> {
    let der = pem_to_der(pem).ok_or(TlsError::Cert(rcgen::Error::CouldNotParseCertificate))?;
    let params = CertificateParams::from_ca_cert_pem(pem)?;
    Ok(Leaf {
        fingerprint: fingerprint_of_der(&der),
        issued_at: params.not_before.unix_timestamp(),
        expires_at: params.not_after.unix_timestamp(),
    })
}

/// Every recorded device name, sorted: the `devices/<name>.crt` stems.
fn device_names(paths: &Paths) -> Result<Vec<String>, TlsError> {
    let entries = match std::fs::read_dir(paths.dir.join("devices")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".crt")) {
            names.push(stem.to_string());
        }
    }
    names.sort();
    Ok(names)
}

fn time_state(expires_at: i64, now: i64) -> (CertificateState, Option<i64>) {
    if expires_at <= now {
        return (CertificateState::Expired, None);
    }
    match reminder_days_left(expires_at, now) {
        Some(days) => (CertificateState::Reminder, Some(days)),
        None => (CertificateState::Ok, None),
    }
}

/// Every recorded device certificate with its lifetime state at `now`, by name.
pub fn list_certificates(paths: &Paths, now: i64) -> Result<Vec<CertificateInfo>, TlsError> {
    let renewals = load(paths)?;
    let revoked = load_revoked(paths);
    let acl = load_acl(paths)?;
    let mut out = Vec::new();
    for name in device_names(paths)? {
        let Some(leaf) = read_leaf(&paths.device_cert(&name))? else {
            continue;
        };
        let renewal = renewals.devices.get(&name);
        let approved = renewal.and_then(|renewal| renewal.approved.as_ref());
        let requested = renewal.and_then(|renewal| renewal.requested_at);
        let (time, reminder) = time_state(leaf.expires_at, now);
        let state = if revoked.contains(&leaf.fingerprint) {
            CertificateState::Revoked
        } else if let Some(approved) = approved {
            // HS2-6GZ1XX: once exported, the host waits for the device to import it.
            if approved.old_expires_at <= now
                && approved.exported_at.is_none()
                && approved.collected_at.is_none()
            {
                CertificateState::ExportNeeded
            } else {
                CertificateState::AwaitingDevice
            }
        } else if time == CertificateState::Expired {
            time
        } else if requested.is_some() {
            CertificateState::RenewalRequested
        } else {
            time
        };
        out.push(CertificateInfo {
            role: acl
                .as_ref()
                .and_then(|acl| acl.devices.get(&leaf.fingerprint).copied()),
            name,
            fingerprint: leaf.fingerprint,
            issued_at: leaf.issued_at,
            expires_at: leaf.expires_at,
            state,
            reminder_days_left: if approved.is_some() { None } else { reminder },
            renewal_requested_at: if approved.is_some() { None } else { requested },
            renewal_approved_at: approved.map(|approved| approved.approved_at),
            renewal_exported_at: approved.and_then(|approved| approved.exported_at),
        });
    }
    Ok(out)
}

/// The host's own leaf at `now`, or `None` before `cert init`.
pub fn host_certificate(paths: &Paths, now: i64) -> Result<Option<HostCertificateInfo>, TlsError> {
    Ok(read_leaf(&paths.server_cert())?.map(|leaf| {
        let (state, reminder_days_left) = time_state(leaf.expires_at, now);
        HostCertificateInfo {
            fingerprint: leaf.fingerprint,
            issued_at: leaf.issued_at,
            expires_at: leaf.expires_at,
            state,
            reminder_days_left,
        }
    }))
}

/// Which recorded device `fingerprint` belongs to: its current leaf (`false`), or the older
/// leaf of an approved renewal it has not collected yet (`true`). Revoked leaves match none.
fn owner_of(
    paths: &Paths,
    renewals: &Renewals,
    fingerprint: &str,
) -> Result<Option<(String, bool)>, TlsError> {
    if load_revoked(paths).contains(fingerprint) {
        return Ok(None);
    }
    for (name, renewal) in &renewals.devices {
        if renewal
            .approved
            .as_ref()
            .is_some_and(|approved| approved.old_fingerprint == fingerprint)
        {
            return Ok(Some((name.clone(), true)));
        }
    }
    for name in device_names(paths)? {
        if read_leaf(&paths.device_cert(&name))?.is_some_and(|leaf| leaf.fingerprint == fingerprint)
        {
            return Ok(Some((name, false)));
        }
    }
    Ok(None)
}

/// The presenting device's view of its own certificate, or `None` for a leaf this store does
/// not record (another store's, or revoked).
pub fn certificate_status(
    paths: &Paths,
    fingerprint: &str,
    now: i64,
) -> Result<Option<DeviceRenewalStatus>, TlsError> {
    let renewals = load(paths)?;
    let Some((name, old)) = owner_of(paths, &renewals, fingerprint)? else {
        return Ok(None);
    };
    let approved = renewals
        .devices
        .get(&name)
        .and_then(|renewal| renewal.approved.as_ref());
    let collected_at = approved
        .filter(|_| old)
        .and_then(|approved| approved.collected_at);
    let (issued_at, expires_at) = match approved {
        Some(approved) if old => (approved.old_issued_at, approved.old_expires_at),
        _ => {
            let leaf = read_leaf(&paths.device_cert(&name))?
                .ok_or_else(|| TlsError::NoSuchDevice(name.clone()))?;
            (leaf.issued_at, leaf.expires_at)
        }
    };
    let requested = renewals
        .devices
        .get(&name)
        .and_then(|renewal| renewal.requested_at);
    let (time, reminder_days_left) = time_state(expires_at, now);
    let state = if old {
        CertificateState::AwaitingDevice
    } else if requested.is_some() {
        CertificateState::RenewalRequested
    } else {
        time
    };
    Ok(Some(DeviceRenewalStatus {
        name,
        issued_at,
        expires_at,
        state,
        reminder_days_left,
        renewal_requested_at: if old { None } else { requested },
        ready: old && collected_at.is_none(),
        collected_at,
    }))
}

/// The presenting device asks the host to renew its certificate. Repeating keeps the first
/// request time; a device with an approved renewal waiting is told to collect it. `None` for
/// a leaf this store does not record.
pub fn request_renewal(
    paths: &Paths,
    fingerprint: &str,
    now: i64,
) -> Result<Option<DeviceRenewalStatus>, TlsError> {
    crate::with_lock(paths, || request_renewal_unlocked(paths, fingerprint, now))
}

fn request_renewal_unlocked(
    paths: &Paths,
    fingerprint: &str,
    now: i64,
) -> Result<Option<DeviceRenewalStatus>, TlsError> {
    let mut renewals = load(paths)?;
    let Some((name, old)) = owner_of(paths, &renewals, fingerprint)? else {
        return Ok(None);
    };
    if !old {
        let entry = renewals.devices.entry(name).or_default();
        if entry.requested_at.is_none() {
            entry.requested_at = Some(now);
            save(paths, &renewals)?;
        }
    }
    certificate_status(paths, fingerprint, now)
}

/// Approve a renewal of `name` (Renew Certificate, `cert renew`), asked for or not, before or
/// after expiry. A new 90-day leaf is recorded under the same name with the same role; the
/// leaf the device uses keeps working until the new one is first used. Approving again before
/// that replaces the unused leaf, which is revoked.
pub fn approve_renewal(paths: &Paths, name: &str, now: i64) -> Result<CertificateInfo, TlsError> {
    crate::with_lock(paths, || approve_renewal_unlocked(paths, name, now))
}

fn approve_renewal_unlocked(
    paths: &Paths,
    name: &str,
    now: i64,
) -> Result<CertificateInfo, TlsError> {
    let current = read_leaf(&paths.device_cert(name))?
        .ok_or_else(|| TlsError::NoSuchDevice(name.to_string()))?;
    if load_revoked(paths).contains(&current.fingerprint) {
        return Err(TlsError::NoSuchDevice(name.to_string()));
    }
    let mut renewals = load(paths)?;
    let previous = renewals
        .devices
        .get(name)
        .and_then(|renewal| renewal.approved.clone());
    let (old_fingerprint, old_issued_at, old_expires_at) = match &previous {
        Some(approved) => (
            approved.old_fingerprint.clone(),
            approved.old_issued_at,
            approved.old_expires_at,
        ),
        None => (
            current.fingerprint.clone(),
            current.issued_at,
            current.expires_at,
        ),
    };
    let mut acl = load_acl(paths)?;
    let role = acl
        .as_ref()
        .and_then(|acl| acl.devices.get(&old_fingerprint).copied());

    let renewed = sign_device(paths, name)?;
    // The key first, then the record, then the leaf: a crash between them leaves the device's
    // working leaf in place.
    std::fs::create_dir_all(paths.dir.join("devices"))?;
    write_atomic(&paths.renewal_key(name), renewed.key_pem.expose(), true)?;
    renewals.devices.insert(
        name.to_string(),
        Renewal {
            requested_at: None,
            approved: Some(Approved {
                approved_at: now,
                old_fingerprint,
                old_issued_at,
                old_expires_at,
                new_fingerprint: renewed.fingerprint.clone(),
                delivered_at: None,
                exported_at: None,
                collected_at: None,
            }),
        },
    );
    save(paths, &renewals)?;
    if let Some(acl) = acl.as_mut() {
        if let Some(previous) = &previous {
            acl.devices.remove(&previous.new_fingerprint);
        }
        if let Some(role) = role {
            acl.devices.insert(renewed.fingerprint.clone(), role);
        }
        save_acl(paths, acl)?;
    }
    write_atomic(&paths.device_cert(name), &renewed.cert_pem, false)?;
    if let Some(previous) = previous {
        add_revoked(paths, &[previous.new_fingerprint])?;
    }
    list_certificates(paths, now)?
        .into_iter()
        .find(|info| info.name == name)
        .ok_or_else(|| TlsError::NoSuchDevice(name.to_string()))
}

fn waiting_material(paths: &Paths, name: &str) -> Result<DeviceCert, TlsError> {
    let key = std::fs::read_to_string(paths.renewal_key(name))
        .map_err(|_| TlsError::NoRenewal(name.to_string()))?;
    let cert_pem = std::fs::read_to_string(paths.device_cert(name))?;
    let leaf = parse_leaf(&cert_pem)?;
    Ok(DeviceCert {
        name: name.to_string(),
        cert_pem,
        key_pem: key.into(),
        ca_pem: std::fs::read_to_string(paths.ca_cert())?,
        fingerprint: leaf.fingerprint,
    })
}

/// The approved renewal for the device presenting `fingerprint`, which must be the older
/// leaf the approval replaces. Any other leaf, this device's new one included, gets `None`.
/// It can be fetched again until the new leaf is first used, unless the device collected it
/// as a one-time `.p12` ([`collect_renewal`]): then [`TlsError::AlreadyCollected`].
pub fn fetch_renewal(
    paths: &Paths,
    fingerprint: &str,
    now: i64,
) -> Result<Option<DeviceCert>, TlsError> {
    crate::with_lock(paths, || fetch_renewal_unlocked(paths, fingerprint, now))
}

fn fetch_renewal_unlocked(
    paths: &Paths,
    fingerprint: &str,
    now: i64,
) -> Result<Option<DeviceCert>, TlsError> {
    let mut renewals = load(paths)?;
    let Some((name, true)) = owner_of(paths, &renewals, fingerprint)? else {
        return Ok(None);
    };
    let approved = renewals
        .devices
        .get_mut(&name)
        .and_then(|renewal| renewal.approved.as_mut());
    if approved
        .as_ref()
        .is_some_and(|approved| approved.collected_at.is_some())
    {
        return Err(TlsError::AlreadyCollected(name));
    }
    let material = waiting_material(paths, &name)?;
    if let Some(approved) = approved
        && approved.delivered_at.is_none()
    {
        approved.delivered_at = Some(now);
        save(paths, &renewals)?;
    }
    Ok(Some(material))
}

/// The device presenting `fingerprint` collects its approved renewal once, to package it as a
/// password-protected `.p12` (HS2-9RNVS5): a browser using an OS-installed certificate cannot
/// store a renewal itself. The same identity rule as [`fetch_renewal`]: only the older leaf the
/// approval replaces, `None` for any other. The collection is recorded at `now` under the TLS
/// lock, so two requests can never both receive the key. It is refused with
/// [`TlsError::AlreadyCollected`] once the key left this approval by any path: a `.p12`
/// collection, a PEM fetch or a host export. The host's Renew Certificate issues a fresh one.
pub fn collect_renewal(
    paths: &Paths,
    fingerprint: &str,
    now: i64,
) -> Result<Option<DeviceCert>, TlsError> {
    crate::with_lock(paths, || collect_renewal_unlocked(paths, fingerprint, now))
}

fn collect_renewal_unlocked(
    paths: &Paths,
    fingerprint: &str,
    now: i64,
) -> Result<Option<DeviceCert>, TlsError> {
    let mut renewals = load(paths)?;
    let Some((name, true)) = owner_of(paths, &renewals, fingerprint)? else {
        return Ok(None);
    };
    let Some(approved) = renewals
        .devices
        .get_mut(&name)
        .and_then(|renewal| renewal.approved.as_mut())
    else {
        return Ok(None);
    };
    if approved.collected_at.is_some()
        || approved.delivered_at.is_some()
        || approved.exported_at.is_some()
    {
        return Err(TlsError::AlreadyCollected(name));
    }
    let material = waiting_material(paths, &name)?;
    approved.collected_at = Some(now);
    save(paths, &renewals)?;
    Ok(Some(material))
}

/// The host's one-time export of an approved renewal, for a device that can no longer collect
/// it itself (its leaf expired). The caller hands it over privately. `cert export`, `cert renew
/// --bundle` and App Settings → Devices → Download Renewal all come here (HS2-6GZ1XX): the
/// export is recorded at `now`, and a second one is refused with
/// [`TlsError::AlreadyExported`] until the host approves a fresh renewal.
pub fn export_renewal(paths: &Paths, name: &str, now: i64) -> Result<DeviceCert, TlsError> {
    // HS2-0BK2SB: locked, so the waiting key and the leaf come from the same approval, and
    // two concurrent exports cannot both read it (HS2-6GZ1XX).
    crate::with_lock(paths, || export_renewal_unlocked(paths, name, now))
}

fn export_renewal_unlocked(paths: &Paths, name: &str, now: i64) -> Result<DeviceCert, TlsError> {
    let mut renewals = load(paths)?;
    let Some(approved) = renewals
        .devices
        .get_mut(name)
        .and_then(|renewal| renewal.approved.as_mut())
    else {
        return Err(TlsError::NoRenewal(name.to_string()));
    };
    if approved.exported_at.is_some() {
        return Err(TlsError::AlreadyExported(name.to_string()));
    }
    // HS2-9RNVS5: the device already collected the key itself as a one-time `.p12`.
    if approved.collected_at.is_some() {
        return Err(TlsError::AlreadyCollected(name.to_string()));
    }
    let material = waiting_material(paths, name)?;
    approved.exported_at = Some(now);
    save(paths, &renewals)?;
    Ok(material)
}

/// Called for each verified handshake: when `fingerprint` is an approved renewal's new leaf,
/// the older leaf is revoked and loses its role, and the waiting key is deleted. Returns
/// whether it retired one. Cheap when no renewal waits: one missing-file check.
pub fn retire_if_renewed(paths: &Paths, fingerprint: &str) -> Result<bool, TlsError> {
    if !paths.renewals().exists() {
        return Ok(false);
    }
    crate::with_lock(paths, || retire_unlocked(paths, fingerprint))
}

fn retire_unlocked(paths: &Paths, fingerprint: &str) -> Result<bool, TlsError> {
    let mut renewals = load(paths)?;
    let Some(name) = renewals
        .devices
        .iter()
        .find(|(_, renewal)| {
            renewal
                .approved
                .as_ref()
                .is_some_and(|approved| approved.new_fingerprint == fingerprint)
        })
        .map(|(name, _)| name.clone())
    else {
        return Ok(false);
    };
    let Some(Renewal {
        approved: Some(approved),
        ..
    }) = renewals.devices.remove(&name)
    else {
        return Ok(false);
    };
    add_revoked(paths, std::slice::from_ref(&approved.old_fingerprint))?;
    if let Some(mut acl) = load_acl(paths)?
        && acl.devices.remove(&approved.old_fingerprint).is_some()
    {
        save_acl(paths, &acl)?;
    }
    remove_if_present(&paths.renewal_key(&name))?;
    save(paths, &renewals)?;
    Ok(true)
}

/// Drop `name`'s renewal record and waiting key (the device is being revoked). Returns the
/// older leaf an approval left working, which the caller revokes too.
pub(crate) fn forget(paths: &Paths, name: &str) -> Result<Option<String>, TlsError> {
    let mut renewals = load(paths)?;
    let removed = renewals.devices.remove(name);
    if removed.is_none() {
        return Ok(None);
    }
    remove_if_present(&paths.renewal_key(name))?;
    save(paths, &renewals)?;
    Ok(removed
        .and_then(|renewal| renewal.approved)
        .map(|approved| approved.old_fingerprint))
}

fn remove_if_present(path: &std::path::Path) -> Result<(), TlsError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Set `name`'s role from App Settings. When this creates the ACL, every other recorded,
/// unrevoked certificate is first listed as read-write, which is what CA membership gave it,
/// so one change never locks the other devices out (`cert role` keeps its explicit switch).
pub fn set_device_role_seeded(
    paths: &Paths,
    name: &str,
    role: DeviceRole,
    now: i64,
) -> Result<String, TlsError> {
    crate::with_lock(paths, || {
        set_device_role_seeded_unlocked(paths, name, role, now)
    })
}

/// The explicit ACL a local manager adopts, preserving existing legacy grants.
/// Call under the TLS material lock before changing the recorded certificates.
pub(crate) fn seeded_acl(paths: &Paths, now: i64) -> Result<DeviceAcl, TlsError> {
    if let Some(acl) = load_acl(paths)? {
        return Ok(acl);
    }
    let mut acl = DeviceAcl::default();
    let renewals = load(paths)?;
    for info in list_certificates(paths, now)? {
        if info.state == CertificateState::Revoked {
            continue;
        }
        acl.devices.insert(info.fingerprint, DeviceRole::ReadWrite);
        if let Some(approved) = renewals
            .devices
            .get(&info.name)
            .and_then(|renewal| renewal.approved.as_ref())
        {
            acl.devices
                .insert(approved.old_fingerprint.clone(), DeviceRole::ReadWrite);
        }
    }
    Ok(acl)
}

fn set_device_role_seeded_unlocked(
    paths: &Paths,
    name: &str,
    role: DeviceRole,
    now: i64,
) -> Result<String, TlsError> {
    if load_acl(paths)?.is_none() {
        save_acl(paths, &seeded_acl(paths, now)?)?;
    }
    let fingerprint = crate::set_device_role(paths, name, role)?;
    // Mid-renewal the device still uses its older leaf: give it the same role.
    if let Some(approved) = load(paths)?
        .devices
        .get(name)
        .and_then(|renewal| renewal.approved.clone())
        && let Some(mut acl) = load_acl(paths)?
    {
        acl.devices.insert(approved.old_fingerprint, role);
        save_acl(paths, &acl)?;
    }
    Ok(fingerprint)
}

/// Re-sign the host's own leaf with the same CA, names and a fresh 397-day lifetime. Devices
/// keep working: they trust the CA, not the leaf. A running mTLS listener picks it up on its
/// next handshake.
pub fn renew_host(paths: &Paths, now: i64) -> Result<HostCertificateInfo, TlsError> {
    crate::with_lock(paths, || renew_host_unlocked(paths, now))
}

fn renew_host_unlocked(paths: &Paths, now: i64) -> Result<HostCertificateInfo, TlsError> {
    if !paths.is_initialized() {
        return Err(TlsError::NotInitialized);
    }
    let previous =
        CertificateParams::from_ca_cert_pem(&std::fs::read_to_string(paths.server_cert())?)?;
    let ca_pem = std::fs::read_to_string(paths.ca_cert())?;
    let ca_key = KeyPair::from_pem(&std::fs::read_to_string(paths.ca_key())?)?;
    let ca_issuer = CertificateParams::from_ca_cert_pem(&ca_pem)?.self_signed(&ca_key)?;
    let key = KeyPair::generate()?;
    let mut params = CertificateParams::new(Vec::<String>::new())?;
    let start = time::OffsetDateTime::now_utc();
    params.not_before = start - time::Duration::days(1);
    params.not_after = start + time::Duration::days(SERVER_CERT_DAYS);
    params
        .distinguished_name
        .push(DnType::CommonName, "hotsheet-server");
    params.subject_alt_names = previous.subject_alt_names;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let cert = params.signed_by(&key, &ca_issuer, &ca_key)?;
    // The key first: a reload that sees the new leaf must find its key. A reload between the
    // two writes fails its key check and keeps the loaded pair.
    write_atomic(&paths.server_key(), &key.serialize_pem(), true)?;
    write_atomic(&paths.server_cert(), &cert.pem(), false)?;
    host_certificate(paths, now)?.ok_or(TlsError::NotInitialized)
}

#[cfg(test)]
mod tests;
