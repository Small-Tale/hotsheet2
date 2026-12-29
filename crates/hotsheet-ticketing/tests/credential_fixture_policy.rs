//! HS2-SFVWN5: synthetic credential fixture activation is debug-only and explicit.

use std::path::Path;

#[test]
fn hs2_sfvwn5_release_and_default_artifacts_refuse_fixture_activation() {
    let available = hotsheet_ticketing::secrets::test_credentials_available();
    assert_eq!(
        available,
        cfg!(all(feature = "test-credentials", debug_assertions))
    );
    if !available {
        assert!(hotsheet_ticketing::secrets::enable_test_credentials().is_err());
    }
}

#[test]
fn hs2_sfvwn5_synthetic_credentials_require_compiled_debug_and_explicit_activation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let source =
        std::fs::read_to_string(root.join("crates/hotsheet-ticketing/src/secrets.rs")).unwrap();
    assert!(source.contains(
        "#[cfg(all(feature = \"test-credentials\", debug_assertions))]\nmod test_credentials;"
    ));
    // NativeKeychain set/get/delete, plus the HS2-R7Y4H0 maintenance refusal.
    assert_eq!(source.matches("if test_credentials::enabled()").count(), 4);
    let fixture = std::fs::read_to_string(
        root.join("crates/hotsheet-ticketing/src/secrets/test_credentials.rs"),
    )
    .unwrap();
    assert!(fixture.contains("AtomicBool::new(false)"));
    assert!(!fixture.contains("platform_get("));
    assert!(!fixture.contains("platform_set("));
    assert!(!fixture.contains("platform_delete("));
    assert!(!fixture.contains("var_os(\"HOME\")"));
    assert!(source.contains("#[ignore = \"native: explicitly opt in on a disposable Windows credential store (HS2-SFVWN5)\"]"));
}
