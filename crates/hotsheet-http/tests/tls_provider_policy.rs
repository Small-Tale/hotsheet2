//! HS2-C51KNF: every outgoing TLS connection uses aws-lc-rs, offering the hybrid post-quantum
//! X25519MLKEM768 key exchange first. rustls deprecates ring's provider for lacking it, so no
//! crate names that provider; the `ring` crate itself stays for hashing, HMAC and randomness.

use std::path::{Path, PathBuf};

use rustls::NamedGroup;

#[test]
fn hs2_c51knf_outgoing_tls_offers_post_quantum_key_exchange_first() {
    let provider = hotsheet_http::crypto_provider();
    let groups: Vec<NamedGroup> = provider
        .kx_groups
        .iter()
        .map(|group| group.name())
        .collect();
    assert_eq!(
        groups.first(),
        Some(&NamedGroup::X25519MLKEM768),
        "{groups:?}"
    );
    assert!(
        groups.contains(&NamedGroup::X25519),
        "X25519 stays the fallback: {groups:?}"
    );
    // The shared agent builds from the same provider.
    let _ = hotsheet_http::tls();
}

fn rust_sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            rust_sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn hs2_c51knf_no_crate_uses_the_ring_tls_provider() {
    // Assembled so this file does not match its own pattern.
    let banned = concat!("crypto::", "ring::");
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    rust_sources(crates, &mut files);
    assert!(
        files.len() > 100,
        "found only {} Rust files under crates/",
        files.len()
    );
    let offenders: Vec<String> = files
        .iter()
        .filter(|path| std::fs::read_to_string(path).unwrap().contains(banned))
        .map(|path| path.strip_prefix(crates).unwrap().display().to_string())
        .collect();
    assert!(
        offenders.is_empty(),
        "use hotsheet_http::crypto_provider() instead of rustls' ring provider: {offenders:?}"
    );
}
