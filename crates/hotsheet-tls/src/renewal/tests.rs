//! HS2-MSXYJN: certificate lifetime states and the device-pulled renewal transitions.

use super::*;
use crate::{init_ca, issue_device, load_revoked, revoke_device, set_device_role};

fn store() -> (tempfile::TempDir, Paths) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path().join("tls"));
    init_ca(&paths, &["site.local".into()]).unwrap();
    (dir, paths)
}

fn wall() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

fn info(paths: &Paths, name: &str, now: i64) -> CertificateInfo {
    list_certificates(paths, now)
        .unwrap()
        .into_iter()
        .find(|info| info.name == name)
        .unwrap()
}

#[test]
fn hs2_msxyjn_reminders_fall_on_the_session_days_counted_back_from_expiry() {
    let issued = 1_000_000_000;
    let expires = issued + 90 * DAY;
    // A 90-day leaf reaches each reminder on exactly the paired session's day (HS2-4B0KSD).
    let session_days = [45, 50, 55, 60]
        .into_iter()
        .chain(65..=89)
        .collect::<Vec<i64>>();
    let mut reached = Vec::new();
    for second in (issued..expires).step_by(3600) {
        if let Some(left) = reminder_days_left(expires, second)
            && reached.last() != Some(&(90 - left))
        {
            reached.push(90 - left);
            // Each reminder starts exactly on its day.
            assert_eq!(second, expires - left * DAY, "day {}", 90 - left);
        }
    }
    assert_eq!(reached, session_days);
    assert_eq!(reminder_days_left(expires, expires - 45 * DAY - 1), None);
    assert_eq!(reminder_days_left(expires, expires), None);
    assert_eq!(reminder_days_left(expires, expires + DAY), None);
}

#[test]
fn hs2_msxyjn_list_reports_each_lifetime_state() {
    let (_dir, paths) = store();
    issue_device(&paths, "laptop").unwrap();
    let now = wall();
    let fresh = info(&paths, "laptop", now);
    assert_eq!(fresh.state, CertificateState::Ok);
    assert_eq!(fresh.role, None, "no ACL yet: CA membership");
    assert!(fresh.expires_at - fresh.issued_at >= 90 * DAY);

    let soon = info(&paths, "laptop", fresh.expires_at - 44 * DAY);
    assert_eq!(soon.state, CertificateState::Reminder);
    assert_eq!(soon.reminder_days_left, Some(45));
    let expired = info(&paths, "laptop", fresh.expires_at);
    assert_eq!(expired.state, CertificateState::Expired);
    assert_eq!(expired.reminder_days_left, None);

    revoke_device(&paths, "laptop").unwrap();
    assert_eq!(info(&paths, "laptop", now).state, CertificateState::Revoked);

    let host = host_certificate(&paths, now).unwrap().unwrap();
    assert_eq!(host.state, CertificateState::Ok);
    assert_eq!(
        host_certificate(&paths, host.expires_at - 10 * DAY)
            .unwrap()
            .unwrap()
            .reminder_days_left,
        Some(10)
    );
    let bare = Paths::at(paths.dir.join("none"));
    assert!(host_certificate(&bare, now).unwrap().is_none());
    assert!(list_certificates(&bare, now).unwrap().is_empty());
}

#[test]
fn hs2_msxyjn_a_request_is_recorded_once_and_only_for_a_recorded_leaf() {
    let (_dir, paths) = store();
    let device = issue_device(&paths, "phone").unwrap();
    let now = wall();
    assert!(
        request_renewal(&paths, &"0".repeat(64), now)
            .unwrap()
            .is_none()
    );
    let asked = request_renewal(&paths, &device.fingerprint, now)
        .unwrap()
        .unwrap();
    assert_eq!(asked.state, CertificateState::RenewalRequested);
    assert_eq!(asked.renewal_requested_at, Some(now));
    assert!(!asked.ready);
    // Asking again keeps the first time.
    let again = request_renewal(&paths, &device.fingerprint, now + 60)
        .unwrap()
        .unwrap();
    assert_eq!(again.renewal_requested_at, Some(now));
    let listed = info(&paths, "phone", now);
    assert_eq!(listed.state, CertificateState::RenewalRequested);
    assert_eq!(listed.renewal_requested_at, Some(now));
    // Expiry outranks a request the host never answered.
    assert_eq!(
        info(&paths, "phone", listed.expires_at + 1).state,
        CertificateState::Expired
    );
}

#[test]
fn hs2_msxyjn_approval_keeps_the_old_leaf_until_the_new_one_is_used() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "desk").unwrap();
    let other = issue_device(&paths, "other").unwrap();
    set_device_role(&paths, "desk", DeviceRole::ReadOnly).unwrap();
    let now = wall();
    request_renewal(&paths, &old.fingerprint, now).unwrap();

    let approved = approve_renewal(&paths, "desk", now + 5).unwrap();
    assert_eq!(approved.state, CertificateState::AwaitingDevice);
    assert_eq!(approved.renewal_approved_at, Some(now + 5));
    assert_eq!(approved.renewal_requested_at, None);
    assert_ne!(approved.fingerprint, old.fingerprint);
    assert_eq!(approved.role, Some(DeviceRole::ReadOnly), "role carried");
    assert!(
        !load_revoked(&paths).contains(&old.fingerprint),
        "old leaf still works"
    );
    let acl = load_acl(&paths).unwrap().unwrap();
    assert_eq!(
        acl.devices.get(&old.fingerprint),
        Some(&DeviceRole::ReadOnly)
    );

    // The device sees the approval through its old leaf only.
    let status = certificate_status(&paths, &old.fingerprint, now + 6)
        .unwrap()
        .unwrap();
    assert!(status.ready);
    assert_eq!(status.state, CertificateState::AwaitingDevice);
    assert_eq!(status.expires_at, info_expiry(&old.cert_pem));
    assert!(
        fetch_renewal(&paths, &other.fingerprint, now)
            .unwrap()
            .is_none()
    );
    assert!(
        fetch_renewal(&paths, &approved.fingerprint, now)
            .unwrap()
            .is_none()
    );
    let material = fetch_renewal(&paths, &old.fingerprint, now + 7)
        .unwrap()
        .unwrap();
    assert_eq!(material.fingerprint, approved.fingerprint);
    assert!(material.key_pem.expose().contains("PRIVATE KEY"));
    assert_eq!(material.ca_pem, old.ca_pem);
    // A lost answer is fetched again with the same old leaf.
    let again = fetch_renewal(&paths, &old.fingerprint, now + 8)
        .unwrap()
        .unwrap();
    assert_eq!(again.key_pem.expose(), material.key_pem.expose());

    // The first handshake with the new leaf retires the old one.
    assert!(!retire_if_renewed(&paths, &old.fingerprint).unwrap());
    assert!(retire_if_renewed(&paths, &approved.fingerprint).unwrap());
    assert!(load_revoked(&paths).contains(&old.fingerprint));
    let acl = load_acl(&paths).unwrap().unwrap();
    assert_eq!(acl.devices.get(&old.fingerprint), None);
    assert_eq!(
        acl.devices.get(&approved.fingerprint),
        Some(&DeviceRole::ReadOnly)
    );
    assert!(!paths.renewal_key("desk").exists(), "waiting key deleted");
    assert!(!paths.renewals().exists());
    assert!(!retire_if_renewed(&paths, &approved.fingerprint).unwrap());
    assert!(
        fetch_renewal(&paths, &old.fingerprint, now)
            .unwrap()
            .is_none()
    );
    assert_eq!(info(&paths, "desk", now).state, CertificateState::Ok);
    let current = certificate_status(&paths, &approved.fingerprint, now)
        .unwrap()
        .unwrap();
    assert!(!current.ready);
}

fn info_expiry(pem: &str) -> i64 {
    parse_leaf(pem).unwrap().expires_at
}

#[test]
fn hs2_msxyjn_approving_again_replaces_the_unused_leaf() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "tab").unwrap();
    let now = wall();
    let first = approve_renewal(&paths, "tab", now).unwrap();
    let second = approve_renewal(&paths, "tab", now + 1).unwrap();
    assert_ne!(first.fingerprint, second.fingerprint);
    let revoked = load_revoked(&paths);
    assert!(revoked.contains(&first.fingerprint), "unused leaf revoked");
    assert!(!revoked.contains(&old.fingerprint));
    let material = fetch_renewal(&paths, &old.fingerprint, now + 2)
        .unwrap()
        .unwrap();
    assert_eq!(material.fingerprint, second.fingerprint);
    assert!(!retire_if_renewed(&paths, &first.fingerprint).unwrap());
}

#[test]
fn hs2_msxyjn_an_expired_device_needs_the_host_export() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "tablet").unwrap();
    let expired_at = info_expiry(&old.cert_pem);
    assert!(matches!(
        export_renewal(&paths, "tablet", expired_at + DAY),
        Err(TlsError::NoRenewal(_))
    ));
    let approved = approve_renewal(&paths, "tablet", expired_at + DAY).unwrap();
    assert_eq!(approved.state, CertificateState::ExportNeeded);
    let exported = export_renewal(&paths, "tablet", expired_at + DAY).unwrap();
    assert_eq!(exported.fingerprint, approved.fingerprint);
    assert!(exported.key_pem.expose().contains("PRIVATE KEY"));
    assert!(matches!(
        approve_renewal(&paths, "ghost", expired_at),
        Err(TlsError::NoSuchDevice(_))
    ));
}

#[test]
fn hs2_6gz1xx_an_export_is_one_time_until_the_host_renews_again() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "tablet").unwrap();
    let after = info_expiry(&old.cert_pem) + DAY;
    let first = approve_renewal(&paths, "tablet", after).unwrap();
    assert_eq!(first.renewal_exported_at, None);

    // The export records itself: the row now waits for the device, and a second export
    // is refused rather than handing the key out again.
    let exported = export_renewal(&paths, "tablet", after + 10).unwrap();
    assert_eq!(exported.fingerprint, first.fingerprint);
    let listed = info(&paths, "tablet", after + 20);
    assert_eq!(listed.state, CertificateState::AwaitingDevice);
    assert_eq!(listed.renewal_exported_at, Some(after + 10));
    assert_eq!(listed.renewal_approved_at, Some(after));
    assert!(matches!(
        export_renewal(&paths, "tablet", after + 30),
        Err(TlsError::AlreadyExported(name)) if name == "tablet"
    ));
    assert!(
        !std::fs::read_to_string(paths.renewals())
            .unwrap()
            .contains("PRIVATE KEY"),
        "the record holds times and fingerprints only"
    );

    // Renewing again issues a fresh leaf, revokes the exported, unused one and allows one
    // more export of the fresh leaf.
    let second = approve_renewal(&paths, "tablet", after + 40).unwrap();
    assert_eq!(second.state, CertificateState::ExportNeeded);
    assert_eq!(second.renewal_exported_at, None);
    assert!(load_revoked(&paths).contains(&first.fingerprint));
    let again = export_renewal(&paths, "tablet", after + 50).unwrap();
    assert_eq!(again.fingerprint, second.fingerprint);

    // The device's first handshake with the imported leaf retires the old one and clears
    // the export with the rest of the record.
    assert!(retire_if_renewed(&paths, &second.fingerprint).unwrap());
    let retired = info(&paths, "tablet", wall());
    assert_eq!(retired.state, CertificateState::Ok);
    assert_eq!(retired.renewal_exported_at, None);
    assert!(matches!(
        export_renewal(&paths, "tablet", after + 70),
        Err(TlsError::NoRenewal(_))
    ));
}

#[test]
fn hs2_6gz1xx_a_still_valid_device_may_be_exported_once_too() {
    let (_dir, paths) = store();
    issue_device(&paths, "desk").unwrap();
    let now = wall();
    approve_renewal(&paths, "desk", now).unwrap();
    export_renewal(&paths, "desk", now + 1).unwrap();
    assert_eq!(
        info(&paths, "desk", now + 2).state,
        CertificateState::AwaitingDevice
    );
    assert!(matches!(
        export_renewal(&paths, "desk", now + 3),
        Err(TlsError::AlreadyExported(_))
    ));
}

#[test]
fn hs2_msxyjn_revoking_mid_renewal_revokes_both_leaves() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "lost").unwrap();
    let approved = approve_renewal(&paths, "lost", wall()).unwrap();
    revoke_device(&paths, "lost").unwrap();
    let revoked = load_revoked(&paths);
    assert!(revoked.contains(&old.fingerprint));
    assert!(revoked.contains(&approved.fingerprint));
    assert!(!paths.renewal_key("lost").exists());
    assert!(
        fetch_renewal(&paths, &old.fingerprint, wall())
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        approve_renewal(&paths, "lost", wall()),
        Err(TlsError::NoSuchDevice(_))
    ));
}

#[test]
fn hs2_msxyjn_a_seeded_role_change_keeps_the_other_devices() {
    let (_dir, paths) = store();
    let a = issue_device(&paths, "a").unwrap();
    let b = issue_device(&paths, "b").unwrap();
    let c = issue_device(&paths, "c").unwrap();
    revoke_device(&paths, "c").unwrap();
    let mid = approve_renewal(&paths, "b", wall()).unwrap();
    set_device_role_seeded(&paths, "a", DeviceRole::ReadOnly, wall()).unwrap();
    let acl = load_acl(&paths).unwrap().unwrap();
    assert_eq!(acl.devices.get(&a.fingerprint), Some(&DeviceRole::ReadOnly));
    assert_eq!(
        acl.devices.get(&b.fingerprint),
        Some(&DeviceRole::ReadWrite)
    );
    assert_eq!(
        acl.devices.get(&mid.fingerprint),
        Some(&DeviceRole::ReadWrite)
    );
    assert_eq!(acl.devices.get(&c.fingerprint), None, "revoked stays out");
    // Mid-renewal, the leaf in use follows the role too.
    set_device_role_seeded(&paths, "b", DeviceRole::ReadOnly, wall()).unwrap();
    let acl = load_acl(&paths).unwrap().unwrap();
    assert_eq!(acl.devices.get(&b.fingerprint), Some(&DeviceRole::ReadOnly));
    assert_eq!(
        acl.devices.get(&mid.fingerprint),
        Some(&DeviceRole::ReadOnly)
    );
}

#[test]
fn hs2_msxyjn_host_renewal_keeps_the_ca_and_names() {
    let (_dir, paths) = store();
    let ca = std::fs::read_to_string(paths.ca_cert()).unwrap();
    let before = host_certificate(&paths, wall()).unwrap().unwrap();
    let after = renew_host(&paths, wall()).unwrap();
    assert_ne!(after.fingerprint, before.fingerprint);
    assert_eq!(std::fs::read_to_string(paths.ca_cert()).unwrap(), ca);
    let params =
        CertificateParams::from_ca_cert_pem(&std::fs::read_to_string(paths.server_cert()).unwrap())
            .unwrap();
    assert!(
        params.subject_alt_names.iter().any(
            |san| matches!(san, rcgen::SanType::DnsName(name) if name.as_str() == "site.local")
        )
    );
    assert!(after.expires_at - after.issued_at >= 397 * DAY);
    let bare = Paths::at(paths.dir.join("none"));
    assert!(matches!(
        renew_host(&bare, wall()),
        Err(TlsError::NotInitialized)
    ));
}

#[test]
fn hs2_msxyjn_concurrent_writers_never_lose_a_revocation() {
    let (_dir, paths) = store();
    let names: Vec<String> = (0..12).map(|index| format!("device-{index}")).collect();
    let issued: Vec<_> = names
        .iter()
        .map(|name| issue_device(&paths, name).unwrap())
        .collect();
    // Approvals, revocations and role changes race on many threads; every one must land.
    std::thread::scope(|scope| {
        for (index, name) in names.iter().enumerate() {
            let paths = &paths;
            scope.spawn(move || {
                if index % 2 == 0 {
                    revoke_device(paths, name).unwrap();
                } else {
                    approve_renewal(paths, name, wall()).unwrap();
                    set_device_role_seeded(paths, name, DeviceRole::ReadOnly, wall()).unwrap();
                }
            });
        }
    });
    let revoked = load_revoked(&paths);
    for (index, device) in issued.iter().enumerate() {
        assert_eq!(
            revoked.contains(&device.fingerprint),
            index % 2 == 0,
            "{}",
            device.name
        );
    }
    let listed = list_certificates(&paths, wall()).unwrap();
    assert_eq!(
        listed
            .iter()
            .filter(|info| info.state == CertificateState::AwaitingDevice)
            .count(),
        6
    );
    assert!(
        listed
            .iter()
            .filter(|info| info.state == CertificateState::AwaitingDevice)
            .all(|info| info.role == Some(DeviceRole::ReadOnly))
    );
}

#[test]
fn hs2_9rnvs5_a_browser_collects_its_renewal_once_and_the_first_handshake_still_retires() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "browser").unwrap();
    let other = issue_device(&paths, "other").unwrap();
    let now = wall();
    // Nothing approved: nothing to collect, and nothing is recorded.
    assert!(
        collect_renewal(&paths, &old.fingerprint, now)
            .unwrap()
            .is_none()
    );
    request_renewal(&paths, &old.fingerprint, now).unwrap();
    let approved = approve_renewal(&paths, "browser", now + 1).unwrap();

    // Only the older leaf the approval replaces collects: not another device, not the new
    // leaf, not an unknown fingerprint.
    for stranger in [&other.fingerprint, &approved.fingerprint, &"0".repeat(64)] {
        assert!(
            collect_renewal(&paths, stranger, now + 2)
                .unwrap()
                .is_none()
        );
    }
    let before = certificate_status(&paths, &old.fingerprint, now + 2)
        .unwrap()
        .unwrap();
    assert!(before.ready);
    assert_eq!(before.collected_at, None);

    let material = collect_renewal(&paths, &old.fingerprint, now + 3)
        .unwrap()
        .unwrap();
    assert_eq!(material.fingerprint, approved.fingerprint);
    assert!(material.key_pem.expose().contains("PRIVATE KEY"));
    assert_eq!(material.ca_pem, old.ca_pem);
    let record = std::fs::read_to_string(paths.renewals()).unwrap();
    assert!(record.contains("\"collected_at\""));
    assert!(
        !record.contains("PRIVATE KEY"),
        "times and fingerprints only"
    );

    // One-time: a repeat, a PEM fetch and a host export are all refused.
    assert!(matches!(
        collect_renewal(&paths, &old.fingerprint, now + 4),
        Err(TlsError::AlreadyCollected(name)) if name == "browser"
    ));
    assert!(matches!(
        fetch_renewal(&paths, &old.fingerprint, now + 4),
        Err(TlsError::AlreadyCollected(_))
    ));
    assert!(matches!(
        export_renewal(&paths, "browser", now + 4),
        Err(TlsError::AlreadyCollected(_))
    ));
    // The device learns it collected; nothing more waits for it.
    let after = certificate_status(&paths, &old.fingerprint, now + 5)
        .unwrap()
        .unwrap();
    assert!(!after.ready);
    assert_eq!(after.collected_at, Some(now + 3));
    assert_eq!(after.state, CertificateState::AwaitingDevice);
    assert_eq!(
        info(&paths, "browser", now + 5).state,
        CertificateState::AwaitingDevice
    );

    // The first handshake with the imported leaf retires the old one, unchanged.
    assert!(retire_if_renewed(&paths, &approved.fingerprint).unwrap());
    assert!(load_revoked(&paths).contains(&old.fingerprint));
    assert!(!paths.renewal_key("browser").exists());
    assert!(
        collect_renewal(&paths, &old.fingerprint, now + 6)
            .unwrap()
            .is_none()
    );
    let current = certificate_status(&paths, &approved.fingerprint, now + 6)
        .unwrap()
        .unwrap();
    assert_eq!(current.collected_at, None);
    assert!(!current.ready);
}

#[test]
fn hs2_9rnvs5_a_pem_fetch_or_host_export_consumes_the_p12_and_renewing_again_recovers() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "browser").unwrap();
    let now = wall();

    // A desktop binding's PEM fetch keeps retrying, but the key has left: no `.p12`.
    approve_renewal(&paths, "browser", now).unwrap();
    fetch_renewal(&paths, &old.fingerprint, now + 1)
        .unwrap()
        .unwrap();
    assert!(matches!(
        collect_renewal(&paths, &old.fingerprint, now + 2),
        Err(TlsError::AlreadyCollected(_))
    ));
    assert!(
        fetch_renewal(&paths, &old.fingerprint, now + 3)
            .unwrap()
            .is_some()
    );

    // Renew Certificate issues a fresh leaf and allows one collection of it.
    let second = approve_renewal(&paths, "browser", now + 4).unwrap();
    let collected = collect_renewal(&paths, &old.fingerprint, now + 5)
        .unwrap()
        .unwrap();
    assert_eq!(collected.fingerprint, second.fingerprint);

    // After a host export the device's `.p12` is refused too.
    let third = approve_renewal(&paths, "browser", now + 6).unwrap();
    assert!(
        load_revoked(&paths).contains(&second.fingerprint),
        "unused leaf revoked"
    );
    export_renewal(&paths, "browser", now + 7).unwrap();
    assert!(matches!(
        collect_renewal(&paths, &old.fingerprint, now + 8),
        Err(TlsError::AlreadyCollected(_))
    ));
    assert!(retire_if_renewed(&paths, &third.fingerprint).unwrap());
}

#[test]
fn hs2_9rnvs5_an_older_record_without_collected_at_still_reads() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "desk").unwrap();
    let now = wall();
    let approved = approve_renewal(&paths, "desk", now).unwrap();
    // A record written before HS2-9RNVS5 carries no `collected_at`, and an unrecorded one
    // is not written back.
    let record = std::fs::read_to_string(paths.renewals()).unwrap();
    assert!(!record.contains("collected_at"));
    let status = certificate_status(&paths, &old.fingerprint, now)
        .unwrap()
        .unwrap();
    assert!(status.ready);
    assert_eq!(status.collected_at, None);
    assert_eq!(
        collect_renewal(&paths, &old.fingerprint, now + 1)
            .unwrap()
            .unwrap()
            .fingerprint,
        approved.fingerprint
    );
}

#[test]
fn hs2_9rnvs5_concurrent_collections_hand_the_key_out_once() {
    let (_dir, paths) = store();
    let old = issue_device(&paths, "browser").unwrap();
    let now = wall();
    approve_renewal(&paths, "browser", now).unwrap();
    let results = std::thread::scope(|scope| {
        let workers = (0..6)
            .map(|_| scope.spawn(|| collect_renewal(&paths, &old.fingerprint, now + 1)))
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    let handed = results
        .iter()
        .filter(|result| matches!(result, Ok(Some(_))))
        .count();
    let refused = results
        .iter()
        .filter(|result| matches!(result, Err(TlsError::AlreadyCollected(_))))
        .count();
    assert_eq!((handed, refused), (1, 5));
}
