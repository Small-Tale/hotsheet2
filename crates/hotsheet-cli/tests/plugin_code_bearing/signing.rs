//! HS2-A14SKY: the headless signing workflow, end to end in an isolated `HOTSHEET_HOME`:
//! an author generates a key and signs, consent shows and pins the signer, an update
//! under another key is refused until `--accept-new-signer`, and a revoked key stops the
//! plugin from starting. Keys live in the test's temporary directory only.

use super::{cli, source_plugin, text};

fn ok(out: &std::process::Output) -> String {
    let (stdout, stderr) = text(out);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    stdout
}

fn fingerprint_of(stdout: &str) -> String {
    stdout
        .split_whitespace()
        .find(|word| word.starts_with("ed25519:"))
        .unwrap_or_else(|| panic!("no fingerprint in {stdout}"))
        .to_string()
}

#[test]
fn hs2_a14sky_sign_install_pin_refuse_a_new_signer_re_consent_and_revoke() {
    let root = tempfile::tempdir().expect("temp");
    let home = root.path().join("home");
    let src = source_plugin(root.path(), "diagnostics");
    let src_arg = src.to_str().expect("utf8");
    let first_key = root.path().join("first.key");
    let other_key = root.path().join("other.key");

    // Unsigned: labelled, and verify-signature says so without failing.
    let out = cli(&home, &["plugin", "verify-signature", src_arg, "--json"]);
    let value: serde_json::Value = serde_json::from_str(&ok(&out)).expect("json");
    assert_eq!(value["state"], "unsigned");
    assert_eq!(value["provenance"], "third-party (unsigned)");

    let first = fingerprint_of(&ok(&cli(
        &home,
        &[
            "plugin",
            "key",
            "generate",
            "--out",
            first_key.to_str().unwrap(),
            "--expires",
            "2999-01-01",
        ],
    )));
    let again = cli(
        &home,
        &[
            "plugin",
            "key",
            "generate",
            "--out",
            first_key.to_str().unwrap(),
        ],
    );
    assert!(!again.status.success(), "a key file is never overwritten");
    let other = fingerprint_of(&ok(&cli(
        &home,
        &[
            "plugin",
            "key",
            "generate",
            "--out",
            other_key.to_str().unwrap(),
        ],
    )));
    assert_ne!(first, other);

    let signed = ok(&cli(
        &home,
        &[
            "plugin",
            "sign",
            src_arg,
            "--key",
            first_key.to_str().unwrap(),
        ],
    ));
    assert!(signed.contains(&first), "{signed}");
    assert!(src.join("hotsheet-plugin.sig").is_file());

    let out = cli(&home, &["plugin", "verify-signature", src_arg, "--json"]);
    let value: serde_json::Value = serde_json::from_str(&ok(&out)).expect("json");
    assert_eq!(value["state"], "new_signer");
    assert_eq!(value["fingerprint"], first.as_str());
    assert_eq!(value["key_expires_at"], "2999-01-01T00:00:00Z");

    // Consent shows the signer and pins it.
    let stdout = ok(&cli(&home, &["plugin", "install", src_arg, "--yes"]));
    assert!(
        stdout.contains(&format!("provenance:   third-party, signed by {first}")),
        "{stdout}"
    );
    assert!(stdout.contains("signer:       new signer"), "{stdout}");
    let stdout = ok(&cli(&home, &["plugin", "key", "list"]));
    assert!(
        stdout.contains("pinned") && stdout.contains(&first),
        "{stdout}"
    );
    let info = ok(&cli(&home, &["plugin", "info", "diag"]));
    assert!(info.contains("matches the key pinned"), "{info}");
    ok(&cli(&home, &["plugin", "verify", "diag"]));

    // An update signed by another key: refused, the installed copy and pin stay.
    std::fs::write(src.join("README.md"), "version two\n").expect("edit");
    ok(&cli(
        &home,
        &[
            "plugin",
            "sign",
            src_arg,
            "--key",
            other_key.to_str().unwrap(),
        ],
    ));
    let out = cli(&home, &["plugin", "verify-signature", src_arg]);
    assert!(!out.status.success());
    let out = cli(&home, &["plugin", "install", src_arg, "--yes"]);
    let (stdout, stderr) = text(&out);
    assert!(!out.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("CHANGED"), "{stdout}");
    assert!(stderr.contains("--accept-new-signer"), "{stderr}");
    let installed = home.join("plugins/diag/README.md");
    assert_eq!(
        std::fs::read_to_string(&installed).unwrap(),
        "docs travel with the plugin\n"
    );
    ok(&cli(&home, &["plugin", "verify", "diag"]));

    // Explicit re-consent pins the new key.
    let stdout = ok(&cli(
        &home,
        &["plugin", "install", src_arg, "--yes", "--accept-new-signer"],
    ));
    assert!(stdout.contains(&other), "{stdout}");
    let list = ok(&cli(&home, &["plugin", "key", "list", "--json"]));
    let value: serde_json::Value = serde_json::from_str(&list).expect("json");
    assert_eq!(value["pins"][0]["fingerprint"], other.as_str());

    // A tampered installed file is refused at trust, naming the file.
    std::fs::write(&installed, "tampered\n").expect("tamper");
    let out = cli(&home, &["plugin", "trust", "diag", "--yes"]);
    let (_, stderr) = text(&out);
    assert!(!out.status.success());
    assert!(
        stderr.contains("README.md changed after it was signed"),
        "{stderr}"
    );
    std::fs::write(&installed, "version two\n").expect("restore");

    // Revoking the key stops the plugin; revoking again changes nothing.
    let stdout = ok(&cli(&home, &["plugin", "key", "revoke", &other]));
    assert!(stdout.contains("Revoked"), "{stdout}");
    let stdout = ok(&cli(&home, &["plugin", "key", "revoke", &other]));
    assert!(stdout.contains("already revoked"), "{stdout}");
    let out = cli(&home, &["plugin", "verify", "diag"]);
    assert!(!out.status.success());
    assert!(text(&out).1.contains("revoked"), "{}", text(&out).1);
    let (stdout, _) = text(&cli(&home, &["plugin", "list"]));
    assert!(
        stdout
            .lines()
            .any(|l| l.starts_with("diag ") && l.contains("revoked")),
        "{stdout}"
    );
    let out = cli(
        &home,
        &["plugin", "trust", "diag", "--yes", "--accept-new-signer"],
    );
    assert!(!out.status.success(), "a revoked key is never re-trusted");
}

#[test]
fn hs2_a14sky_malformed_keys_and_signatures_fail_cleanly() {
    let root = tempfile::tempdir().expect("temp");
    let home = root.path().join("home");
    let src = source_plugin(root.path(), "diagnostics");
    let src_arg = src.to_str().expect("utf8");
    let key = root.path().join("bad.key");
    std::fs::write(&key, "{}").expect("key");
    let out = cli(
        &home,
        &["plugin", "sign", src_arg, "--key", key.to_str().unwrap()],
    );
    assert!(!out.status.success());
    assert!(!src.join("hotsheet-plugin.sig").exists());

    std::fs::write(src.join("hotsheet-plugin.sig"), "not json").expect("sig");
    let out = cli(&home, &["plugin", "verify-signature", src_arg, "--json"]);
    assert!(!out.status.success());
    let value: serde_json::Value =
        serde_json::from_str(&text(&out).0).expect("json even on refusal");
    assert_eq!(value["state"], "invalid");
    let out = cli(&home, &["plugin", "install", src_arg, "--yes"]);
    assert!(!out.status.success());
    assert!(text(&out).1.contains("malformed"), "{}", text(&out).1);
    assert!(!home.join("plugins/diag").exists(), "nothing installed");

    let out = cli(&home, &["plugin", "key", "revoke", "ed25519:nothex"]);
    assert!(!out.status.success());
    let out = cli(
        &home,
        &[
            "plugin",
            "key",
            "generate",
            "--out",
            root.path().join("old.key").to_str().unwrap(),
            "--expires",
            "2001-01-01",
        ],
    );
    assert!(!out.status.success(), "a key cannot be born expired");
}
