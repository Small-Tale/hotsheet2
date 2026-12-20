//! HS2-KQ8NEP: real CLI coverage of `cert issue|renew|export --p12`: password sources, the
//! generated passphrase printed once, private never-overwritten files, and the one-time export
//! shared with `--bundle`.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};

use assert_cmd::Command;
use p12_keystore::KeyStore;
use predicates::prelude::*;

const PASSWORD: &str = "synthetic passphrase one";

struct Fixture {
    store: tempfile::TempDir,
    home: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Fixture {
            store: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
        };
        fixture
            .hs()
            .args(["init", "--prefix", "HS"])
            .assert()
            .success();
        fixture.cert(&["init"]).assert().success();
        fixture
    }

    fn hs(&self) -> Command {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .env_clear()
            .env(
                coverage_profile::ENV,
                coverage_profile::child_path(self.home.path().join("cert-p12-%p-%m.profraw")),
            )
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.home.path())
            .env("USERPROFILE", self.home.path())
            .env("HOTSHEET_HOME", self.home.path())
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env("HOTSHEET_AI_TOOL_PROBES", "off")
            .current_dir(self.store.path())
            .arg("-C")
            .arg(self.store.path());
        command
    }

    fn cert(&self, args: &[&str]) -> Command {
        let mut command = self.hs();
        command.arg("cert").args(args);
        command
    }

    fn path(&self, name: &str) -> PathBuf {
        self.store.path().join(name)
    }
}

fn json(output: &std::process::Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The package opens with `password` and holds the device's key with its leaf and the CA.
fn assert_package(file: &Path, password: &str, device: &str) {
    let store = KeyStore::from_pkcs12(&std::fs::read(file).unwrap(), password).unwrap();
    let (alias, chain) = store.private_key_chain().unwrap();
    assert_eq!(alias, device);
    assert_eq!(chain.chain().len(), 2);
    assert!(chain.chain()[0].subject().contains(device));
    assert!(!chain.key().is_empty());
    assert!(KeyStore::from_pkcs12(&std::fs::read(file).unwrap(), "a wrong passphrase").is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", file.display());
    }
}

#[test]
fn hs2_kq8nep_issue_p12_reads_a_password_file_and_refuses_to_overwrite() {
    let fixture = Fixture::new();
    let password = fixture.path("password.txt");
    std::fs::write(&password, format!("{PASSWORD}\n")).unwrap();
    let p12 = fixture.path("laptop.p12");
    let output = fixture
        .cert(&[
            "issue",
            "laptop",
            "--role",
            "read-only",
            "--p12",
            p12.to_str().unwrap(),
            "--password-file",
            password.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let answer = json(&output);
    assert_eq!(answer["device"], "laptop");
    assert_eq!(answer["role"], "read_only");
    assert_eq!(answer["passphrase_generated"], false);
    assert!(
        answer.get("passphrase").is_none(),
        "a chosen passphrase is never echoed"
    );
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!printed.contains(PASSWORD));
    assert!(!printed.contains("PRIVATE KEY"));
    assert_package(&p12, PASSWORD, "laptop");

    // An existing file is never replaced, and nothing is issued for the refused call.
    fixture
        .cert(&[
            "issue",
            "desk",
            "--p12",
            p12.to_str().unwrap(),
            "--password-file",
            password.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
    let listed = json(&fixture.cert(&["list", "--json"]).output().unwrap());
    let names: Vec<&str> = listed["certificates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["laptop"]);
}

#[test]
fn hs2_kq8nep_issue_p12_reads_stdin_and_refuses_weak_or_misplaced_passwords() {
    let fixture = Fixture::new();
    let p12 = fixture.path("phone.p12");
    // Too short: refused before the certificate is issued.
    fixture
        .cert(&[
            "issue",
            "phone",
            "--p12",
            p12.to_str().unwrap(),
            "--password-stdin",
        ])
        .write_stdin("too short\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("at least 12 characters"));
    assert!(!p12.exists());
    // The passphrase is never an argument, and --p12 needs a file and excludes --bundle.
    fixture
        .cert(&[
            "issue",
            "phone",
            "--p12",
            p12.to_str().unwrap(),
            "--password",
            PASSWORD,
        ])
        .assert()
        .failure();
    fixture
        .cert(&["issue", "phone", "--p12", "-"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("never written to stdout"));
    fixture
        .cert(&[
            "issue",
            "phone",
            "--p12",
            p12.to_str().unwrap(),
            "--bundle",
            fixture.path("phone.json").to_str().unwrap(),
        ])
        .assert()
        .failure();
    fixture
        .cert(&["issue", "phone", "--password-stdin"])
        .assert()
        .failure();
    let listed = json(&fixture.cert(&["list", "--json"]).output().unwrap());
    assert_eq!(listed["certificates"].as_array().unwrap().len(), 0);

    fixture
        .cert(&[
            "issue",
            "phone",
            "--p12",
            p12.to_str().unwrap(),
            "--password-stdin",
        ])
        .write_stdin(format!("{PASSWORD}\r\n"))
        .assert()
        .success();
    assert_package(&p12, PASSWORD, "phone");
}

#[test]
fn hs2_kq8nep_a_generated_passphrase_is_printed_once_and_opens_the_package() {
    let fixture = Fixture::new();
    let p12 = fixture.path("tablet.p12");
    let output = fixture
        .cert(&["issue", "tablet", "--p12", p12.to_str().unwrap()])
        .output()
        .unwrap();
    let answer = json(&output);
    assert_eq!(answer["passphrase_generated"], true);
    let passphrase = answer["passphrase"].as_str().unwrap().to_owned();
    assert_eq!(passphrase.len(), 29);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stdout.matches(&passphrase).count(), 1, "printed once");
    assert!(!stderr.contains(&passphrase));
    assert!(stderr.contains("saved nowhere"), "{stderr}");
    assert_package(&p12, &passphrase, "tablet");
    // Nothing under the Hot Sheet home keeps it.
    for entry in walk(fixture.home.path()) {
        if let Ok(text) = std::fs::read(&entry) {
            assert!(
                !String::from_utf8_lossy(&text).contains(&passphrase),
                "{} holds the passphrase",
                entry.display()
            );
        }
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn hs2_kq8nep_a_p12_export_is_one_time_and_consumes_the_bundle_export_too() {
    let fixture = Fixture::new();
    let password = fixture.path("password.txt");
    std::fs::write(&password, PASSWORD).unwrap();
    let password = password.to_str().unwrap();
    fixture.cert(&["issue", "kiosk"]).assert().success();
    // Nothing to export before a renewal is approved; neither flag consumes anything.
    let early = fixture.path("early.p12");
    fixture
        .cert(&[
            "export",
            "kiosk",
            "--p12",
            early.to_str().unwrap(),
            "--password-file",
            password,
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cert renew first"));
    assert!(!early.exists());
    // Export needs one output.
    fixture
        .cert(&["export", "kiosk"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--bundle").and(predicate::str::contains("--p12")));

    fixture.cert(&["renew", "kiosk"]).assert().success();
    let first = fixture.path("kiosk-renewal.p12");
    let answer = json(
        &fixture
            .cert(&[
                "export",
                "kiosk",
                "--p12",
                first.to_str().unwrap(),
                "--password-file",
                password,
            ])
            .output()
            .unwrap(),
    );
    assert_eq!(answer["device"], "kiosk");
    assert!(
        answer["next"]
            .as_str()
            .unwrap()
            .contains("retires the old certificate")
    );
    assert_package(&first, PASSWORD, "kiosk");
    let listed = json(&fixture.cert(&["list", "--json"]).output().unwrap());
    assert!(listed["certificates"][0]["renewal_exported_at"].is_i64());

    // A second .p12 export of the same approval is refused ...
    let second = fixture.path("kiosk-again.p12");
    fixture
        .cert(&[
            "export",
            "kiosk",
            "--p12",
            second.to_str().unwrap(),
            "--password-file",
            password,
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exported"))
        .stderr(predicate::str::contains("PRIVATE KEY").not());
    assert!(!second.exists());
    // ... and so is a pairing bundle: the export is one-time in either format.
    let bundle = fixture.path("kiosk-renewal.json");
    fixture
        .cert(&["export", "kiosk", "--bundle", bundle.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exported"));
    assert!(!bundle.exists());

    // A fresh renewal exports again, straight from `cert renew --p12` with a generated passphrase.
    let renewed = fixture.path("kiosk-renewed.p12");
    let answer = json(
        &fixture
            .cert(&["renew", "kiosk", "--p12", renewed.to_str().unwrap()])
            .output()
            .unwrap(),
    );
    let passphrase = answer["passphrase"].as_str().unwrap();
    assert_package(&renewed, passphrase, "kiosk");
    // That one is consumed as well.
    fixture
        .cert(&["export", "kiosk", "--bundle", bundle.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exported"));
}

#[test]
fn hs2_kq8nep_a_bundle_export_consumes_the_p12_export() {
    let fixture = Fixture::new();
    let password = fixture.path("password.txt");
    std::fs::write(&password, PASSWORD).unwrap();
    fixture.cert(&["issue", "build"]).assert().success();
    fixture.cert(&["renew", "build"]).assert().success();
    let bundle = fixture.path("build-renewal.json");
    fixture
        .cert(&["export", "build", "--bundle", bundle.to_str().unwrap()])
        .assert()
        .success();
    let p12 = fixture.path("build-renewal.p12");
    fixture
        .cert(&[
            "export",
            "build",
            "--p12",
            p12.to_str().unwrap(),
            "--password-file",
            password.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exported"));
    assert!(!p12.exists());
}
