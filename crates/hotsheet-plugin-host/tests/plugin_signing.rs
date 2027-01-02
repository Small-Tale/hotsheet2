//! HS2-A14SKY: author signatures on third-party code-bearing plugins, the signer pinned on
//! first consent, key expiry and local revocation (docs/38 §38.7.1). Every key is made in
//! a temporary directory at test time; no key is checked in and no keychain is touched.

use std::path::{Path, PathBuf};

use hotsheet_plugin_host::signature::{
    self, SIGNATURE_FILE, SignatureProblem, SignatureStatus, SigningKey,
};
use hotsheet_plugin_host::trust::PinState;
use hotsheet_plugin_host::{TrustError, TrustStore, code_plugin};
use time::{Duration, OffsetDateTime};

const ID: &str = "acme";

fn manifest(version: &str) -> String {
    format!(
        r#"id = "{ID}"
display_name = "Acme"
version = "{version}"
protocol = {{ min = 1, max = 1 }}
capabilities = ["diagnostics"]

[executable]
program = "bin/run"
"#
    )
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    store: TrustStore,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let store = TrustStore::new(&root.join("home"));
        Fixture {
            _tmp: tmp,
            root,
            store,
        }
    }

    /// A package directory named `name` holding a manifest and an executable.
    fn package(&self, name: &str, version: &str) -> PathBuf {
        let dir = self.root.join(name);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("manifest.toml"), manifest(version)).unwrap();
        std::fs::write(dir.join("bin/run"), b"synthetic executable v1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("bin/run"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        dir
    }

    fn key(&self, name: &str, expires: Option<OffsetDateTime>) -> SigningKey {
        let path = self.root.join(format!("{name}.key"));
        signature::generate_key(&path, expires).unwrap();
        signature::load_key(&path).unwrap()
    }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn status(fx: &Fixture, dir: &Path) -> SignatureStatus {
    fx.store.review(ID, dir).unwrap().signer.status
}

fn fingerprint(key: &SigningKey) -> String {
    key.fingerprint()
}

#[test]
fn hs2_a14sky_a_valid_signature_is_shown_pinned_and_starts() {
    let fx = Fixture::new();
    let dir = fx.package("pkg", "1.0.0");
    let key = fx.key("author", None);
    let signer = signature::sign(&dir, &key, now()).unwrap();
    assert_eq!(signer.fingerprint, fingerprint(&key));
    assert!(signature::is_fingerprint(&signer.fingerprint));

    let review = fx.store.review(ID, &dir).unwrap();
    assert_eq!(review.digest, TrustStore::digest(&dir).unwrap());
    assert_eq!(review.signer.pin, PinState::New);
    assert_eq!(review.signer.state(), "new_signer");
    assert!(
        review
            .signer
            .provenance()
            .contains(&format!("signed by {}", key.fingerprint()))
    );
    assert!(review.signer.refusal(ID).is_none());

    fx.store
        .approve_reviewed(ID, &dir, &review.digest)
        .expect("a valid signature from a new signer is approved and pinned");
    let pin = fx.store.pin(ID).unwrap().expect("pinned");
    assert_eq!(pin.fingerprint, key.fingerprint());
    fx.store
        .check(ID, &dir)
        .expect("the approved package starts");
    assert_eq!(
        fx.store.review(ID, &dir).unwrap().signer.pin,
        PinState::Matches
    );
    assert_eq!(
        code_plugin::trust_state(&fx.store, ID, &dir),
        "trusted".to_string()
    );
}

#[test]
fn hs2_a14sky_a_tampered_added_or_removed_file_is_refused_and_named() {
    let fx = Fixture::new();
    let key = fx.key("author", None);

    let dir = fx.package("edited", "1.0.0");
    signature::sign(&dir, &key, now()).unwrap();
    std::fs::write(dir.join("bin/run"), b"synthetic executable v2\n").unwrap();
    assert_eq!(
        status(&fx, &dir),
        SignatureStatus::Invalid(SignatureProblem::FileChanged("bin/run".into()))
    );
    let digest = TrustStore::digest(&dir).unwrap();
    let refused = fx.store.approve_reviewed(ID, &dir, &digest).unwrap_err();
    assert!(
        matches!(refused, TrustError::SignatureInvalid { .. }),
        "{refused}"
    );
    assert!(refused.to_string().contains("bin/run changed"), "{refused}");
    assert!(fx.store.approval(ID).unwrap().is_none(), "nothing trusted");

    let dir = fx.package("added", "1.0.0");
    signature::sign(&dir, &key, now()).unwrap();
    std::fs::write(dir.join("bin/extra"), b"payload").unwrap();
    assert_eq!(
        status(&fx, &dir),
        SignatureStatus::Invalid(SignatureProblem::FileAdded("bin/extra".into()))
    );

    let dir = fx.package("removed", "1.0.0");
    std::fs::write(dir.join("README"), b"docs").unwrap();
    signature::sign(&dir, &key, now()).unwrap();
    std::fs::remove_file(dir.join("README")).unwrap();
    assert_eq!(
        status(&fx, &dir),
        SignatureStatus::Invalid(SignatureProblem::FileRemoved("README".into()))
    );
}

#[test]
fn hs2_a14sky_a_tampered_manifest_is_refused_as_such() {
    let fx = Fixture::new();
    let dir = fx.package("pkg", "1.0.0");
    let key = fx.key("author", None);
    signature::sign(&dir, &key, now()).unwrap();
    std::fs::write(dir.join("manifest.toml"), manifest("1.0.1")).unwrap();
    assert_eq!(
        status(&fx, &dir),
        SignatureStatus::Invalid(SignatureProblem::ManifestChanged)
    );
    let refusal = fx.store.review(ID, &dir).unwrap().signer.refusal(ID);
    assert!(
        refusal
            .unwrap()
            .to_string()
            .contains("manifest.toml changed after it was signed")
    );
}

#[test]
fn hs2_a14sky_the_wrong_key_after_pinning_needs_re_consent() {
    let fx = Fixture::new();
    let first = fx.key("first", None);
    let other = fx.key("other", None);
    let dir = fx.package("pkg", "1.0.0");
    signature::sign(&dir, &first, now()).unwrap();
    fx.store.approve(ID, &dir).unwrap();

    // An update signed by another key.
    std::fs::write(dir.join("manifest.toml"), manifest("1.1.0")).unwrap();
    signature::sign(&dir, &other, now()).unwrap();
    let review = fx.store.review(ID, &dir).unwrap();
    assert!(matches!(review.signer.pin, PinState::Changed { .. }));
    assert_eq!(review.signer.state(), "signer_changed");
    assert!(review.signer.describe(ID).contains("--accept-new-signer"));
    let refused = fx
        .store
        .approve_reviewed(ID, &dir, &review.digest)
        .unwrap_err();
    assert_eq!(
        refused,
        TrustError::SignerChanged {
            id: ID.into(),
            pinned: Some(first.fingerprint()),
            current: Some(other.fingerprint()),
        }
    );
    assert_eq!(
        fx.store.pin(ID).unwrap().unwrap().fingerprint,
        first.fingerprint(),
        "the refusal keeps the pin"
    );
    assert!(
        fx.store.check(ID, &dir).is_err(),
        "the update does not start"
    );

    // An update that drops its signature is a signer change too.
    std::fs::remove_file(dir.join(SIGNATURE_FILE)).unwrap();
    let review = fx.store.review(ID, &dir).unwrap();
    assert_eq!(review.signer.status, SignatureStatus::Unsigned);
    assert!(matches!(
        fx.store.approve_reviewed(ID, &dir, &review.digest),
        Err(TrustError::SignerChanged { current: None, .. })
    ));
}

#[test]
fn hs2_a14sky_explicit_re_consent_pins_the_new_key() {
    let fx = Fixture::new();
    let first = fx.key("first", None);
    let other = fx.key("other", None);
    let dir = fx.package("pkg", "1.0.0");
    signature::sign(&dir, &first, now()).unwrap();
    fx.store.approve(ID, &dir).unwrap();
    signature::sign(&dir, &other, now() + Duration::seconds(1)).unwrap();
    let digest = fx.store.review(ID, &dir).unwrap().digest;

    fx.store
        .approve_consented(ID, &dir, &digest, true)
        .expect("accept new signer");
    assert_eq!(
        fx.store.pin(ID).unwrap().unwrap().fingerprint,
        other.fingerprint()
    );
    fx.store.check(ID, &dir).unwrap();
    assert_eq!(
        fx.store.review(ID, &dir).unwrap().signer.pin,
        PinState::Matches
    );

    // Re-consenting to an unsigned package drops the pin.
    std::fs::remove_file(dir.join(SIGNATURE_FILE)).unwrap();
    let digest = fx.store.review(ID, &dir).unwrap().digest;
    fx.store.approve_consented(ID, &dir, &digest, true).unwrap();
    assert!(fx.store.pin(ID).unwrap().is_none());
    fx.store.check(ID, &dir).unwrap();
}

#[test]
fn hs2_a14sky_pins_survive_removal_of_the_approval() {
    let fx = Fixture::new();
    let first = fx.key("first", None);
    let other = fx.key("other", None);
    let dir = fx.package("pkg", "1.0.0");
    signature::sign(&dir, &first, now()).unwrap();
    fx.store.approve(ID, &dir).unwrap();
    assert!(fx.store.revoke(ID).unwrap());
    signature::sign(&dir, &other, now()).unwrap();
    assert!(matches!(
        fx.store.approve(ID, &dir),
        Err(TrustError::SignerChanged { .. })
    ));
}

#[test]
fn hs2_a14sky_an_expired_key_is_refused_at_signing_consent_and_start() {
    let fx = Fixture::new();
    let expires = now() + Duration::days(30);
    let key = fx.key("short", Some(expires));
    let dir = fx.package("pkg", "1.0.0");

    assert!(
        signature::sign(&dir, &key, expires + Duration::seconds(1))
            .unwrap_err()
            .contains("expired")
    );
    signature::sign(&dir, &key, now()).unwrap();
    let review = fx.store.review(ID, &dir).unwrap();
    assert!(review.signer.refusal(ID).is_none());
    assert!(review.signer.provenance().contains("key expires"));
    fx.store.approve(ID, &dir).unwrap();

    let later = expires + Duration::days(1);
    let review = fx.store.review_at(ID, &dir, later).unwrap();
    assert!(matches!(
        review.signer.refusal(ID),
        Some(TrustError::KeyExpired { .. })
    ));
    assert!(matches!(
        fx.store
            .approve_at(ID, &dir, Some(&review.digest), true, later),
        Err(TrustError::KeyExpired { .. })
    ));
    assert!(matches!(
        fx.store.check_at(ID, &dir, None, later),
        Err(TrustError::KeyExpired { .. })
    ));
    fx.store
        .check_at(ID, &dir, None, expires - Duration::seconds(1))
        .expect("still valid before expiry");
}

#[test]
fn hs2_a14sky_a_pin_keeps_the_earliest_expiry_a_key_declared() {
    let fx = Fixture::new();
    let soon = now() + Duration::days(10);
    let key_path = fx.root.join("author.key");
    signature::generate_key(&key_path, Some(soon)).unwrap();
    let key = signature::load_key(&key_path).unwrap();
    let dir = fx.package("pkg", "1.0.0");
    signature::sign(&dir, &key, now()).unwrap();
    fx.store.approve(ID, &dir).unwrap();

    // The same key with a later declared expiry: its own key file edited by the holder.
    let later = now() + Duration::days(400);
    let mut file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&key_path).unwrap()).unwrap();
    file["expires_at"] = signature::format_time(later).into();
    let extended = fx.root.join("extended.key");
    std::fs::write(&extended, serde_json::to_vec(&file).unwrap()).unwrap();
    let extended = signature::load_key(&extended).unwrap();
    assert_eq!(extended.fingerprint(), key.fingerprint());
    std::fs::write(dir.join("manifest.toml"), manifest("1.0.1")).unwrap();
    signature::sign(&dir, &extended, now()).unwrap();

    let review = fx.store.review(ID, &dir).unwrap();
    assert_eq!(review.signer.pin, PinState::Matches);
    let soon_text = signature::format_time(soon);
    assert_eq!(
        review.signer.key_expires_at.as_deref(),
        Some(soon_text.as_str())
    );
    fx.store.approve(ID, &dir).unwrap();
    assert_eq!(
        fx.store.pin(ID).unwrap().unwrap().key_expires_at.as_deref(),
        Some(soon_text.as_str()),
        "re-signing cannot extend a pinned key's life"
    );
    assert!(matches!(
        fx.store
            .check_at(ID, &dir, None, soon + Duration::seconds(1)),
        Err(TrustError::KeyExpired { .. })
    ));
}

#[test]
fn hs2_a14sky_a_revoked_key_is_refused_and_revocation_is_idempotent() {
    let fx = Fixture::new();
    let key = fx.key("author", None);
    let dir = fx.package("pkg", "1.0.0");
    signature::sign(&dir, &key, now()).unwrap();
    fx.store.approve(ID, &dir).unwrap();
    fx.store.check(ID, &dir).unwrap();

    assert!(fx.store.revoke_key(&key.fingerprint()).unwrap());
    assert!(
        !fx.store.revoke_key(&key.fingerprint()).unwrap(),
        "repeating changes nothing"
    );
    assert_eq!(fx.store.revoked_keys().unwrap().len(), 1);
    assert_eq!(
        fx.store.check(ID, &dir),
        Err(TrustError::KeyRevoked {
            id: ID.into(),
            fingerprint: key.fingerprint(),
        })
    );
    assert_eq!(
        code_plugin::trust_state(&fx.store, ID, &dir),
        "signing key revoked"
    );
    let review = fx.store.review(ID, &dir).unwrap();
    assert_eq!(review.signer.state(), "revoked");
    assert!(matches!(
        fx.store.approve_consented(ID, &dir, &review.digest, true),
        Err(TrustError::KeyRevoked { .. })
    ));
    assert!(matches!(
        fx.store.revoke_key("not-a-fingerprint"),
        Err(TrustError::Unreadable(_))
    ));
}

#[test]
fn hs2_a14sky_an_unsigned_package_is_allowed_and_labelled() {
    let fx = Fixture::new();
    let dir = fx.package("pkg", "1.0.0");
    let review = fx.store.review(ID, &dir).unwrap();
    assert_eq!(review.signer.status, SignatureStatus::Unsigned);
    assert_eq!(review.signer.pin, PinState::Unsigned);
    assert_eq!(review.signer.state(), "unsigned");
    assert_eq!(review.signer.provenance(), "third-party (unsigned)");
    assert!(review.signer.describe(ID).contains("unsigned"));

    let manifest = code_plugin::read_source(&dir).unwrap();
    let reviewed = code_plugin::review(&fx.store, &manifest, &dir, None).unwrap();
    assert!(
        reviewed
            .disclosure
            .contains("provenance:   third-party (unsigned)"),
        "{}",
        reviewed.disclosure
    );
    assert!(reviewed.disclosure.contains("signer:       none (unsigned"));
    reviewed.consentable(ID, false).unwrap();
    fx.store
        .approve_reviewed(ID, &dir, &reviewed.digest)
        .unwrap();
    assert!(fx.store.pin(ID).unwrap().is_none());
    fx.store.check(ID, &dir).unwrap();
}

#[test]
fn hs2_a14sky_malformed_signature_files_are_refused() {
    let fx = Fixture::new();
    let key = fx.key("author", None);
    let dir = fx.package("pkg", "1.0.0");
    signature::sign(&dir, &key, now()).unwrap();
    let good: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join(SIGNATURE_FILE)).unwrap()).unwrap();

    let edit = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut value = good.clone();
        change(&mut value);
        serde_json::to_vec(&value).unwrap()
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("not json", b"{ nope".to_vec()),
        ("empty", Vec::new()),
        (
            "unknown field",
            edit(&|v| {
                v["registry"] = "x".into();
            }),
        ),
        (
            "unknown format",
            edit(&|v| {
                v["format"] = "hotsheet-plugin-signature/v9".into();
            }),
        ),
        (
            "unknown algorithm",
            edit(&|v| {
                v["algorithm"] = "rsa".into();
            }),
        ),
        (
            "bad base64 key",
            edit(&|v| {
                v["public_key"] = "!!!".into();
            }),
        ),
        (
            "short key",
            edit(&|v| {
                v["public_key"] = "AAAA".into();
            }),
        ),
        (
            "short signature",
            edit(&|v| {
                v["signature"] = "AAAA".into();
            }),
        ),
        (
            "bad time",
            edit(&|v| {
                v["signed_at"] = "yesterday".into();
            }),
        ),
        (
            "unsorted files",
            edit(&|v| {
                v["files"].as_array_mut().unwrap().reverse();
            }),
        ),
        (
            "duplicate file",
            edit(&|v| {
                let first = v["files"][0].clone();
                v["files"].as_array_mut().unwrap().insert(0, first);
            }),
        ),
        (
            "traversal path",
            edit(&|v| {
                v["files"][0]["path"] = "../escape".into();
            }),
        ),
        (
            "control character path",
            edit(&|v| {
                v["files"][0]["path"] = "a\nb".into();
            }),
        ),
        (
            "uppercase digest",
            edit(&|v| {
                let upper = v["files"][0]["sha256"].as_str().unwrap().to_uppercase();
                v["files"][0]["sha256"] = upper.into();
            }),
        ),
        (
            "manifest not signed",
            edit(&|v| {
                v["files"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|f| f["path"] != "manifest.toml");
            }),
        ),
        (
            "lists itself",
            edit(&|v| {
                v["files"].as_array_mut().unwrap().push(serde_json::json!({
                    "path": SIGNATURE_FILE, "size": 1, "sha256": "0".repeat(64)
                }));
            }),
        ),
    ];
    for (name, bytes) in cases {
        std::fs::write(dir.join(SIGNATURE_FILE), &bytes).unwrap();
        let status = status(&fx, &dir);
        assert!(
            matches!(
                status,
                SignatureStatus::Invalid(SignatureProblem::Malformed(_))
            ),
            "{name}: {status:?}"
        );
        let digest = TrustStore::digest(&dir).unwrap();
        assert!(
            matches!(
                fx.store.approve_consented(ID, &dir, &digest, true),
                Err(TrustError::SignatureInvalid { .. })
            ),
            "{name}: malformed signatures are never trusted"
        );
    }

    // Well-formed but signed over other bytes.
    let forged = edit(&|v| {
        v["plugin_version"] = "9.9.9".into();
    });
    std::fs::write(dir.join(SIGNATURE_FILE), forged).unwrap();
    assert_eq!(
        status(&fx, &dir),
        SignatureStatus::Invalid(SignatureProblem::BadSignature)
    );
    assert!(fx.store.approval(ID).unwrap().is_none());
    assert!(fx.store.pin(ID).unwrap().is_none());
}

#[test]
fn hs2_a14sky_verification_is_idempotent_and_changes_nothing() {
    let fx = Fixture::new();
    let key = fx.key("author", None);
    let dir = fx.package("pkg", "1.0.0");
    signature::sign(&dir, &key, now()).unwrap();
    let at = now();
    let first = fx.store.review_at(ID, &dir, at).unwrap();
    assert!(!fx.store.path().exists(), "review writes nothing");
    assert_eq!(first, fx.store.review_at(ID, &dir, at).unwrap());

    let digest = fx.store.approve(ID, &dir).unwrap();
    let approvals = std::fs::read(fx.store.path()).unwrap();
    for _ in 0..3 {
        fx.store.check(ID, &dir).unwrap();
        let review = fx.store.review_at(ID, &dir, at).unwrap();
        assert_eq!(review.digest, digest);
        assert_eq!(review.signer.pin, PinState::Matches);
    }
    assert_eq!(
        std::fs::read(fx.store.path()).unwrap(),
        approvals,
        "checks and reviews never rewrite approvals"
    );
    assert_eq!(fx.store.approve(ID, &dir).unwrap(), digest);
    assert_eq!(
        std::fs::read(fx.store.path()).unwrap(),
        approvals,
        "approving the same signed bytes again records the same approval"
    );
}

#[test]
fn hs2_a14sky_an_approvals_file_from_before_signing_still_reads() {
    let fx = Fixture::new();
    let dir = fx.package("pkg", "1.0.0");
    let digest = TrustStore::digest(&dir).unwrap();
    std::fs::create_dir_all(fx.store.path().parent().unwrap()).unwrap();
    std::fs::write(
        fx.store.path(),
        format!(r#"{{"schema":1,"approvals":{{"{ID}":{{"digest":"{digest}"}}}}}}"#),
    )
    .unwrap();
    fx.store.check(ID, &dir).unwrap();
    assert!(fx.store.pin(ID).unwrap().is_none());
    assert!(fx.store.approval(ID).unwrap().unwrap().signer.is_none());
}

#[test]
fn hs2_a14sky_install_refuses_a_new_signer_before_replacing_the_install() {
    let fx = Fixture::new();
    let first = fx.key("first", None);
    let other = fx.key("other", None);
    let plugins = fx.root.join("home/plugins");

    let v1 = fx.package("v1", "1.0.0");
    signature::sign(&v1, &first, now()).unwrap();
    let manifest = code_plugin::read_source(&v1).unwrap();
    let reviewed = code_plugin::review(&fx.store, &manifest, &v1, None).unwrap();
    assert!(reviewed.disclosure.contains("signer:       new signer"));
    code_plugin::install(&v1, &plugins, &fx.store, &reviewed.digest, false).unwrap();
    let installed = plugins.join(ID);
    let approved = fx.store.approval(ID).unwrap().unwrap();
    assert_eq!(
        approved.signer.as_ref().unwrap().fingerprint,
        first.fingerprint()
    );

    let v2 = fx.package("v2", "2.0.0");
    signature::sign(&v2, &other, now()).unwrap();
    let manifest = code_plugin::read_source(&v2).unwrap();
    let reviewed = code_plugin::review(&fx.store, &manifest, &v2, None).unwrap();
    assert!(
        reviewed.disclosure.contains("CHANGED"),
        "{}",
        reviewed.disclosure
    );
    assert!(matches!(
        reviewed.consentable(ID, false),
        Err(TrustError::SignerChanged { .. })
    ));
    reviewed.consentable(ID, true).unwrap();
    let error = code_plugin::install(&v2, &plugins, &fx.store, &reviewed.digest, false)
        .unwrap_err()
        .to_string();
    assert!(error.contains("--accept-new-signer"), "{error}");
    assert!(
        std::fs::read_to_string(installed.join("manifest.toml"))
            .unwrap()
            .contains("1.0.0"),
        "the earlier install stays"
    );
    assert_eq!(fx.store.approval(ID).unwrap().unwrap(), approved);
    fx.store.check(ID, &installed).unwrap();

    code_plugin::install(&v2, &plugins, &fx.store, &reviewed.digest, true).unwrap();
    assert_eq!(
        fx.store.pin(ID).unwrap().unwrap().fingerprint,
        other.fingerprint()
    );
    fx.store.check(ID, &installed).unwrap();
}

#[test]
fn hs2_a14sky_key_files_are_private_and_never_overwritten() {
    let fx = Fixture::new();
    let path = fx.root.join("author.key");
    let fp = signature::generate_key(&path, None).unwrap();
    assert!(signature::is_fingerprint(&fp));
    assert!(signature::generate_key(&path, None).is_err());
    assert_eq!(signature::load_key(&path).unwrap().fingerprint(), fp);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "owner-only");
    }
    std::fs::write(&path, b"{}").unwrap();
    assert!(signature::load_key(&path).is_err());
}

#[test]
fn hs2_a14sky_the_signed_payload_is_canonical() {
    let fx = Fixture::new();
    let key = fx.key("author", None);
    let dir = fx.package("pkg", "1.0.0");
    std::fs::write(dir.join("B"), b"b").unwrap();
    std::fs::write(dir.join("a"), b"a").unwrap();
    signature::sign(&dir, &key, now()).unwrap();
    let file = signature::parse(&std::fs::read(dir.join(SIGNATURE_FILE)).unwrap()).expect("parses");
    let paths: Vec<&str> = file.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["B", "a", "bin/run", "manifest.toml"], "byte order");
    let payload = String::from_utf8(signature::signed_payload(&file)).unwrap();
    let lines: Vec<&str> = payload.lines().collect();
    assert_eq!(lines[0], "format hotsheet-plugin-signature/v1");
    assert_eq!(lines[1], "algorithm ed25519");
    assert_eq!(lines[3], format!("plugin-id {ID}"));
    assert_eq!(lines[4], "plugin-version 1.0.0");
    assert_eq!(lines[6], "key-expires-at none");
    assert_eq!(lines[7], "files 4");
    assert!(lines[8].ends_with(" 1 B"));
    assert!(payload.ends_with(" manifest.toml\n"));
    assert_eq!(lines.len(), 12);
}
