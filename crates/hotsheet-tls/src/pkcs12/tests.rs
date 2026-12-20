//! HS2-KQ8NEP: `.p12` device packages: contents, algorithms, passwords and passphrases.

use super::*;
use crate::{Paths, fingerprint_of_der, init_ca, issue_device, pem_to_der};

const PASSWORD: &str = "correct horse battery";

fn device(name: &str) -> (tempfile::TempDir, DeviceCert) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path().join("tls"));
    init_ca(&paths, &[]).unwrap();
    let device = issue_device(&paths, name).unwrap();
    (dir, device)
}

/// Whether `haystack` contains `needle` as a contiguous byte run.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn hs2_kq8nep_package_round_trips_leaf_key_and_ca_under_the_device_name() {
    let (_dir, device) = device("synthetic-phone");
    let p12 = package_device(&device, PASSWORD).unwrap();
    let store = KeyStore::from_pkcs12(&p12, PASSWORD).unwrap();
    let (alias, chain) = store.private_key_chain().expect("a private key chain");
    assert_eq!(
        alias, "synthetic-phone",
        "the friendly name is the device name"
    );
    let certs = chain.chain();
    assert_eq!(certs.len(), 2, "leaf and CA");
    let leaf_der = pem_to_der(&device.cert_pem).unwrap();
    assert_eq!(certs[0].as_der(), leaf_der.as_slice());
    assert_eq!(fingerprint_of_der(certs[0].as_der()), device.fingerprint);
    assert_eq!(
        certs[1].as_der(),
        pem_to_der(&device.ca_pem).unwrap().as_slice()
    );
    assert_eq!(
        certs[0].issuer(),
        certs[1].subject(),
        "the leaf chains to the CA"
    );
    let key = rcgen::KeyPair::from_pem(device.key_pem.expose()).unwrap();
    assert_eq!(chain.key(), key.serialize_der().as_slice());
}

#[test]
fn hs2_kq8nep_package_uses_the_legacy_compatible_algorithms() {
    let (_dir, device) = device("synthetic-tablet");
    let p12 = package_device(&device, PASSWORD).unwrap();
    // pbeWithSHAAnd3-KeyTripleDES-CBC (1.2.840.113549.1.12.1.3) for keys and certificates ...
    let triple_des = [
        0x06, 0x0a, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x03,
    ];
    assert!(contains(&p12, &triple_des));
    // ... never PBES2 (1.2.840.113549.1.5.13), which older iOS and macOS refuse ...
    let pbes2 = [
        0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d,
    ];
    assert!(!contains(&p12, &pbes2));
    // ... and a SHA-1 (1.3.14.3.2.26) MAC.
    let sha1 = [0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a];
    assert!(contains(&p12, &sha1));
    // The private key never appears in the clear.
    let key = rcgen::KeyPair::from_pem(device.key_pem.expose()).unwrap();
    assert!(!contains(&p12, &key.serialize_der()));
}

#[test]
fn hs2_kq8nep_a_wrong_password_cannot_open_the_package() {
    let (_dir, device) = device("synthetic-laptop");
    let p12 = package_device(&device, PASSWORD).unwrap();
    assert!(KeyStore::from_pkcs12(&p12, "correct horse battery!").is_err());
    assert!(KeyStore::from_pkcs12(&p12, "").is_err());
}

#[test]
fn hs2_kq8nep_short_empty_long_and_control_passwords_are_refused() {
    let (_dir, device) = device("synthetic-kiosk");
    assert!(matches!(
        package_device(&device, ""),
        Err(Pkcs12Error::EmptyPassword)
    ));
    assert!(matches!(
        package_device(&device, "elevenchars"),
        Err(Pkcs12Error::ShortPassword)
    ));
    assert!(matches!(
        check_password(&"x".repeat(MAX_PASSWORD_CHARS + 1)),
        Err(Pkcs12Error::LongPassword)
    ));
    assert!(matches!(
        check_password("twelve chars\n"),
        Err(Pkcs12Error::ControlCharacter)
    ));
    // Length counts characters, not bytes: twelve two-byte characters pass, eleven do not.
    assert!(check_password(&"é".repeat(12)).is_ok());
    assert!(matches!(
        check_password(&"é".repeat(11)),
        Err(Pkcs12Error::ShortPassword)
    ));
    assert!(check_password("twelve chars").is_ok());
    let message = Pkcs12Error::ShortPassword.to_string();
    assert!(message.contains("at least 12 characters"), "{message}");
}

#[test]
fn hs2_kq8nep_generated_passphrases_are_long_unambiguous_and_distinct() {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..64 {
        let passphrase = generate_passphrase().unwrap();
        let text = passphrase.expose();
        assert_eq!(text.len(), 29, "{text}");
        let groups: Vec<&str> = text.split('-').collect();
        assert_eq!(groups.len(), 6);
        assert!(groups.iter().all(|group| group.len() == 4));
        assert!(
            text.chars()
                .filter(|c| *c != '-')
                .all(|c| PASSPHRASE_ALPHABET.contains(&(c as u8)))
        );
        assert!(!text.contains(['i', 'l', 'o', 'u']));
        check_password(text).unwrap();
        // HS2-7AJ57B: its `Debug` never prints it.
        assert_eq!(format!("{passphrase:?}"), "<redacted>");
        assert!(seen.insert(text.to_owned()), "a repeated passphrase");
    }
}

#[test]
fn hs2_kq8nep_a_generated_passphrase_opens_its_package() {
    let (_dir, device) = device("synthetic-desktop");
    let passphrase = generate_passphrase().unwrap();
    let p12 = package_device(&device, passphrase.expose()).unwrap();
    let store = KeyStore::from_pkcs12(&p12, passphrase.expose()).unwrap();
    assert_eq!(store.private_key_chain().unwrap().0, "synthetic-desktop");
}

#[test]
fn hs2_kq8nep_file_names_name_the_device() {
    assert_eq!(
        p12_file_name("synthetic-phone", false),
        "synthetic-phone.p12"
    );
    assert_eq!(
        p12_file_name("synthetic-phone", true),
        "synthetic-phone-renewal.p12"
    );
}

/// A second, independent reader when one is installed: OpenSSL decrypts the archive, verifies
/// its MAC and finds the key and both certificates. Skips quietly without `openssl` on PATH; the
/// in-process round trip above is the mandatory check.
#[test]
fn hs2_kq8nep_openssl_reads_the_package_when_available() {
    let Ok(version) = std::process::Command::new("openssl")
        .arg("version")
        .output()
    else {
        eprintln!("openssl is not installed; skipping the external reader check");
        return;
    };
    if !version.status.success() {
        eprintln!("openssl is not usable; skipping the external reader check");
        return;
    }
    let (dir, device) = device("synthetic-openssl");
    let p12 = package_device(&device, PASSWORD).unwrap();
    let archive = dir.path().join("device.p12");
    let password = dir.path().join("password");
    std::fs::write(&archive, &p12).unwrap();
    std::fs::write(&password, PASSWORD).unwrap();
    let pass = format!("file:{}", password.display());
    let read = |extra: &[&str]| {
        let mut command = std::process::Command::new("openssl");
        command
            .args(["pkcs12", "-in"])
            .arg(&archive)
            .args(["-passin", &pass])
            .args(extra);
        command.output().unwrap()
    };
    let certs = read(&["-nokeys"]);
    assert!(
        certs.status.success(),
        "{}",
        String::from_utf8_lossy(&certs.stderr)
    );
    let out = String::from_utf8_lossy(&certs.stdout);
    assert_eq!(out.matches("BEGIN CERTIFICATE").count(), 2, "{out}");
    assert!(out.contains("synthetic-openssl"), "{out}");
    let keys = read(&["-nocerts", "-nodes"]);
    assert!(
        keys.status.success(),
        "{}",
        String::from_utf8_lossy(&keys.stderr)
    );
    assert!(String::from_utf8_lossy(&keys.stdout).contains("PRIVATE KEY"));
    // A wrong password fails the MAC.
    std::fs::write(&password, "not the passphrase").unwrap();
    assert!(!read(&["-nokeys"]).status.success());
}
