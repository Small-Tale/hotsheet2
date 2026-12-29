//! HS2-R7Y4H0: tests must never reach the developer's login keychain.
//!
//! Early test runs wrote native items straight to the macOS login keychain: one
//! `permission-rules-v3-*` item per disposable rules file and a code-hash partition on the
//! machine master per test binary. Today every native access goes through `secrets.rs`,
//! whose adapter refuses under `cfg(test)` (HS2-SFVWN5) and when the cargo-forced
//! `HOTSHEET_NATIVE_SECRETS=deny` is set (HS2-XTQHPK). This file pins both halves: no
//! other source calls a native credential API, and no test lifts the deny except the
//! one Linux test that drives a fake `secret-tool` shim.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if !matches!(name.as_ref(), "target" | "node_modules" | ".git") {
                rust_sources(&path, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

fn workspace_sources() -> Vec<(String, String)> {
    let root = root();
    let mut files = Vec::new();
    rust_sources(&root.join("crates"), &mut files);
    rust_sources(&root.join("clients/web/src-tauri"), &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let relative = path
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (relative, std::fs::read_to_string(&path).unwrap())
        })
        .collect()
}

const SECRETS: &str = "crates/hotsheet-ticketing/src/secrets.rs";
const SELF: &str = "crates/hotsheet-ticketing/tests/native_keychain_policy.rs";

#[test]
fn hs2_r7y4h0_native_credential_apis_live_only_in_the_guarded_adapter() {
    const NATIVE_APIS: [&str; 10] = [
        "security_framework::passwords",
        "security_framework::item",
        "SecItemCopyMatching",
        "CredReadW",
        "CredWriteW",
        "CredDeleteW",
        "CredEnumerate",
        "Command::new(\"secret-tool\")",
        "Command::new(\"security\")",
        "keyring::",
    ];
    let mut offenders = Vec::new();
    for (path, source) in workspace_sources() {
        if path == SECRETS || path == SELF {
            continue;
        }
        for api in NATIVE_APIS {
            if source.contains(api) {
                offenders.push(format!("{path}: {api}"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "HS2-R7Y4H0: native credential calls belong behind the guarded adapter in {SECRETS}: {offenders:#?}"
    );
}

#[test]
fn hs2_r7y4h0_every_native_call_site_sits_behind_the_test_guards() {
    let file = std::fs::read_to_string(root().join(SECRETS)).unwrap();
    // The opt-in, ignored Windows adapter test in `mod tests` drives the platform calls
    // on a disposable store (HS2-SFVWN5); only production call sites are pinned here.
    let source = file.split("\n#[cfg(test)]\nmod tests {").next().unwrap();
    let calls = |name: &str| {
        source.matches(&format!("{name}(")).count() - source.matches(&format!("fn {name}(")).count()
    };
    // `NativeKeychain::{set,get,delete}` plus `prune_native_item` and `native_inventory`.
    // A new call site must add its own refusal for `cfg(test)` and the deny switch.
    assert_eq!(calls("platform_set"), 1);
    assert_eq!(calls("platform_get"), 1);
    assert_eq!(calls("platform_delete"), 2);
    assert_eq!(calls("platform_list_accounts"), 1);
    assert_eq!(source.matches("native_maintenance_allowed()?;").count(), 2);
    let guard = source
        .split("fn native_maintenance_allowed()")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    for refusal in [
        "test_credentials::enabled()",
        "cfg!(test)",
        "native_secrets_denied()",
    ] {
        assert!(guard.contains(refusal), "maintenance guard lacks {refusal}");
    }
}

#[test]
fn hs2_r7y4h0_only_the_linux_shim_test_lifts_the_keychain_deny() {
    let mut lifts = Vec::new();
    for (path, source) in workspace_sources() {
        if path == SELF {
            continue;
        }
        for (index, line) in source.lines().enumerate() {
            let lifts_deny = (line.contains("env_remove(") || line.contains("remove_var("))
                && (line.contains("HOTSHEET_NATIVE_SECRETS")
                    || line.contains("NATIVE_SECRETS_ENV"));
            let other_value = line.contains("\"HOTSHEET_NATIVE_SECRETS\", \"")
                && !line.contains("\"HOTSHEET_NATIVE_SECRETS\", \"deny\"");
            if lifts_deny || other_value {
                lifts.push(format!("{path}:{}", index + 1));
            }
        }
    }
    assert_eq!(
        lifts.len(),
        1,
        "HS2-R7Y4H0: unexpected keychain deny lifts: {lifts:#?}"
    );
    assert!(lifts[0].starts_with("crates/hotsheet-cli/tests/cli.rs:"));
    let cli = std::fs::read_to_string(root().join("crates/hotsheet-cli/tests/cli.rs")).unwrap();
    let shim_test = cli
        .split("fn key_registry_cli_uses_os_adapter_without_persisting_secret()")
        .collect::<Vec<_>>();
    assert_eq!(shim_test.len(), 2);
    assert!(
        shim_test[0]
            .trim_end()
            .ends_with("#[cfg(target_os = \"linux\")]\n#[test]"),
        "the deny lift must stay in a Linux-only test that drives a fake secret-tool"
    );
    assert!(shim_test[1].contains("command.env_remove(\"HOTSHEET_NATIVE_SECRETS\")"));
}
