use super::*;

#[test]
fn hs2_kq8nep_enrollment_package_is_recorded_with_explicit_role() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path().join("tls"));
    crate::init_ca(
        &paths,
        &[
            "synthetic.example".into(),
            "::1".into(),
            "0.0.0.0".into(),
            "*.example".into(),
        ],
    )
    .unwrap();
    assert_eq!(
        hosts(&paths).unwrap(),
        ["localhost", "127.0.0.1", "synthetic.example", "::1"]
    );
    assert_eq!(ca_fingerprint(&paths).unwrap().len(), 64);
    let old = crate::issue_device(&paths, "existing").unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let password = "synthetic passphrase";
    assert!(issue_package(&paths, "phone", DeviceRole::ReadOnly, "short", now).is_err());
    assert!(!paths.device_cert("phone").exists());
    assert!(crate::load_acl(&paths).unwrap().is_none());
    assert!(issue_package(&paths, "phone", DeviceRole::Deny, password, now).is_err());
    let bytes = issue_package(&paths, "phone", DeviceRole::ReadOnly, password, now).unwrap();
    let store = p12_keystore::KeyStore::from_pkcs12(&bytes, password).unwrap();
    let (alias, chain) = store.private_key_chain().unwrap();
    assert_eq!(alias, "phone");
    let fingerprint = crate::fingerprint_of_der(chain.chain()[0].as_der());
    let acl = crate::load_acl(&paths).unwrap().unwrap();
    assert_eq!(acl.devices[&old.fingerprint], DeviceRole::ReadWrite);
    assert_eq!(acl.devices[&fingerprint], DeviceRole::ReadOnly);
    assert!(!paths.renewal_key("phone").exists());
    assert!(matches!(
        issue_package(&paths, "phone", DeviceRole::ReadWrite, password, now),
        Err(TlsError::DeviceExists(_))
    ));
    assert_eq!(
        crate::load_acl(&paths).unwrap().unwrap().devices,
        acl.devices
    );
}

#[test]
fn hs2_kq8nep_failed_leaf_publication_restores_the_prior_acl() {
    for explicit in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path().join("tls"));
        crate::init_ca(&paths, &[]).unwrap();
        let prior = crate::issue_device(&paths, "existing").unwrap();
        if explicit {
            crate::set_device_role(&paths, "existing", DeviceRole::ReadOnly).unwrap();
        }
        // The atomic leaf write cannot replace a temporary path which is a directory.
        // This happens after the role has been recorded, so the prior ACL must be restored.
        let blocked = paths.dir.join("devices/phone.crt.tmp");
        std::fs::create_dir(&blocked).unwrap();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        assert!(
            issue_package(
                &paths,
                "phone",
                DeviceRole::ReadOnly,
                "synthetic passphrase",
                now
            )
            .is_err()
        );
        assert!(!paths.device_cert("phone").exists());
        let acl = crate::load_acl(&paths).unwrap();
        if explicit {
            let acl = acl.unwrap();
            assert_eq!(acl.devices.len(), 1);
            assert_eq!(acl.devices[&prior.fingerprint], DeviceRole::ReadOnly);
        } else {
            assert!(acl.is_none());
        }
        std::fs::remove_dir(blocked).unwrap();
        assert!(
            issue_package(
                &paths,
                "phone",
                DeviceRole::ReadOnly,
                "synthetic passphrase",
                now
            )
            .is_ok()
        );
    }
}
