//! HS2-KQ8NEP: certificate material for one-time server-owned device enrollment.

use rcgen::{CertificateParams, SanType};

use crate::{DeviceRole, Paths, TlsError};

/// Concrete names from the signed host leaf. Wildcards and unspecified addresses are not
/// enrollment destinations. Only these names may appear in an enrollment URL.
pub fn hosts(paths: &Paths) -> Result<Vec<String>, TlsError> {
    let pem = std::fs::read_to_string(paths.server_cert())?;
    let params = CertificateParams::from_ca_cert_pem(&pem)?;
    let mut hosts = Vec::new();
    for san in params.subject_alt_names {
        let host = match san {
            SanType::IpAddress(ip) if !ip.is_unspecified() && !ip.is_multicast() => ip.to_string(),
            SanType::DnsName(name) if valid_dns_name(name.as_str()) => {
                name.as_str().to_ascii_lowercase()
            }
            _ => continue,
        };
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    Ok(hosts)
}

fn valid_dns_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.as_bytes()[0].is_ascii_alphanumeric()
                && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// Fingerprint of the CA the phone must trust before opening the HTTPS enrollment URL.
pub fn ca_fingerprint(paths: &Paths) -> Result<String, TlsError> {
    let pem = std::fs::read_to_string(paths.ca_cert())?;
    let der = crate::pem_to_der(&pem).ok_or(rcgen::Error::CouldNotParseCertificate)?;
    Ok(crate::fingerprint_of_der(&der))
}

/// Check a proposed name before opening a listener, and again under lock at redemption.
pub fn check_name(paths: &Paths, name: &str) -> Result<(), TlsError> {
    if !paths.is_initialized() {
        return Err(TlsError::NotInitialized);
    }
    if !crate::valid_device_name(name) {
        return Err(TlsError::InvalidName(name.to_owned()));
    }
    if paths.device_cert(name).try_exists()? {
        return Err(TlsError::DeviceExists(name.to_owned()));
    }
    Ok(())
}

/// Issue only on redemption. No private key is written to disk. Package before making any
/// changes, and record the role before handing out the package; the lock serializes issuance
/// with CLI certificate operations and keeps prior legacy grants when creating an ACL.
pub fn issue_package(
    paths: &Paths,
    name: &str,
    role: DeviceRole,
    password: &str,
    now: i64,
) -> Result<Vec<u8>, TlsError> {
    if role == DeviceRole::Deny {
        return Err(TlsError::InvalidEnrollmentRole);
    }
    crate::with_lock(paths, || {
        check_name(paths, name)?;
        let device = crate::sign_device(paths, name)?;
        let package = crate::package_device(&device, password)?;
        let previous_acl = crate::load_acl(paths)?;
        let mut acl = crate::renewal::seeded_acl(paths, now)?;
        acl.devices.insert(device.fingerprint, role);
        std::fs::create_dir_all(paths.dir.join("devices"))?;
        // Publish the explicit role before the leaf. An interruption between the two writes
        // may leave an unused fingerprint, but cannot leave a recorded certificate that a
        // later renewal would mistakenly treat as legacy read-write access. No key is saved.
        crate::save_acl(paths, &acl)?;
        if let Err(error) = crate::write_atomic(&paths.device_cert(name), &device.cert_pem, false) {
            // Restore the prior ACL on a recoverable failure while still holding the lock.
            if let Some(previous) = previous_acl {
                crate::save_acl(paths, &previous)?;
            } else {
                std::fs::remove_file(paths.acl())?;
            }
            return Err(error.into());
        }
        Ok(package)
    })
}

#[cfg(test)]
mod tests;
