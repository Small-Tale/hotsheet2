//! Shared build-revision recipe used by the CLI and host launch adapters.

use std::path::PathBuf;

pub(crate) fn emit_workspace_revision() {
    println!("cargo:rerun-if-env-changed=HOT_SHEET_BUILD_REVISION");
    for path in [
        "Cargo.toml",
        "build.rs",
        "src",
        "../../Cargo.toml",
        "../../Cargo.lock",
        "../../crates",
        "../../plugins",
        "../../.claude/skills/hotsheet",
        "../../.agents/skills/hotsheet",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }

    if let Some(revision) = crate::source_revision::explicit_build_revision(
        std::env::var_os("HOT_SHEET_BUILD_REVISION").as_deref(),
    ) {
        println!("cargo:rustc-env=HOT_SHEET_BUILD_REVISION={revision}");
        return;
    }

    let root =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir")).join("../..");
    let revision = crate::source_revision::revision_for_source_root(&root)
        .expect("hash Hot Sheet workspace source for the local build");
    println!("cargo:rustc-env=HOT_SHEET_BUILD_REVISION={revision}");
    println!(
        "cargo:rustc-env=HOT_SHEET_LOCAL_SOURCE_ROOT={}",
        root.display()
    );
}
