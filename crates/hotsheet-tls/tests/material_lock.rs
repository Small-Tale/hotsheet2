//! HS2-0BK2SB: the TLS material lock holds across processes, the way the CLI and the server
//! share one TLS directory. Each test re-runs this test binary as separate child processes
//! (selected by `MATERIAL_LOCK_CHILD`) that write the same material at the same time.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use base64::Engine as _;
use hotsheet_tls::{
    DeviceRole, Paths, init_ca, issue_device, load_acl, load_revoked, read_server_pair, renew_host,
    revoke_device, set_device_role,
};
use rcgen::KeyPair;

const CHILD: &str = "MATERIAL_LOCK_CHILD";
const DIR: &str = "MATERIAL_LOCK_DIR";
const INDEX: &str = "MATERIAL_LOCK_INDEX";
const WRITERS: usize = 4;
const DEVICES_PER_WRITER: usize = 6;
const HOST_RENEWALS: usize = 12;

fn device(writer: usize, number: usize) -> String {
    format!("w{writer}-d{number}")
}

/// Start this test binary again, running only `test` in child mode.
fn spawn_child(test: &str, role: &str, dir: &Path, index: usize) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, role)
        .env(DIR, dir)
        .env(INDEX, index.to_string())
        .spawn()
        .unwrap()
}

fn child_role() -> Option<(String, PathBuf, usize)> {
    let role = std::env::var(CHILD).ok()?;
    let dir = PathBuf::from(std::env::var(DIR).unwrap());
    let index = std::env::var(INDEX).unwrap().parse().unwrap();
    Some((role, dir, index))
}

fn wait_ok(mut child: Child) {
    assert!(child.wait().unwrap().success(), "a writer process failed");
}

#[test]
fn hs2_0bk2sb_writers_in_separate_processes_never_lose_an_update() {
    if let Some((role, dir, writer)) = child_role() {
        assert_eq!(role, "revoke");
        let paths = Paths::at(dir);
        // Each process changes only its own devices, so any loss is one writer's
        // read-modify-write of `acl.json` or `revoked` overwriting another's.
        for number in 0..DEVICES_PER_WRITER {
            set_device_role(&paths, &device(writer, number), DeviceRole::ReadOnly).unwrap();
            revoke_device(&paths, &device(writer, number)).unwrap();
        }
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::at(home.path().join("tls"));
    init_ca(&paths, &[]).unwrap();
    let mut fingerprints = Vec::new();
    for writer in 0..WRITERS {
        for number in 0..DEVICES_PER_WRITER {
            fingerprints.push(
                issue_device(&paths, &device(writer, number))
                    .unwrap()
                    .fingerprint,
            );
        }
    }
    let children: Vec<Child> = (0..WRITERS)
        .map(|writer| {
            spawn_child(
                "hs2_0bk2sb_writers_in_separate_processes_never_lose_an_update",
                "revoke",
                &paths.dir,
                writer,
            )
        })
        .collect();
    children.into_iter().for_each(wait_ok);

    let revoked = load_revoked(&paths);
    let acl = load_acl(&paths).unwrap().expect("roles were set");
    for fingerprint in &fingerprints {
        assert!(revoked.contains(fingerprint), "a revocation was lost");
        assert_eq!(
            acl.devices.get(fingerprint),
            Some(&DeviceRole::ReadOnly),
            "a role update was lost"
        );
    }
    assert_eq!(revoked.len(), WRITERS * DEVICES_PER_WRITER);
}

/// Whether `cert_pem`'s public key is `key_pem`'s: the key's raw public point appears in the
/// certificate's DER.
fn pair_matches(cert_pem: &str, key_pem: &str) -> bool {
    let body: String = cert_pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .unwrap();
    let raw = KeyPair::from_pem(key_pem)
        .unwrap()
        .public_key_raw()
        .to_vec();
    der.windows(raw.len()).any(|window| window == raw)
}

#[test]
fn hs2_0bk2sb_a_reader_never_pairs_one_host_renewal_with_another() {
    if let Some((role, dir, _)) = child_role() {
        assert_eq!(role, "renew-host");
        let paths = Paths::at(dir);
        for _ in 0..HOST_RENEWALS {
            renew_host(&paths, 0).unwrap();
        }
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::at(home.path().join("tls"));
    init_ca(&paths, &[]).unwrap();
    let mut renewer = spawn_child(
        "hs2_0bk2sb_a_reader_never_pairs_one_host_renewal_with_another",
        "renew-host",
        &paths.dir,
        0,
    );
    let mut reads = 0usize;
    let done = loop {
        let pair = read_server_pair(&paths).unwrap();
        assert!(
            pair_matches(&pair.cert_pem, pair.key_pem.expose()),
            "read {reads}: the host leaf and key came from different renewals"
        );
        reads += 1;
        if let Some(status) = renewer.try_wait().unwrap() {
            break status;
        }
    };
    assert!(done.success(), "the renewing process failed");
    assert!(reads > 0);
    let last = read_server_pair(&paths).unwrap();
    assert!(pair_matches(&last.cert_pem, last.key_pem.expose()));
}
