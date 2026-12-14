//! HS2-4TCTEW policy: tests spawn workspace binaries only through the stable snapshot in
//! `crates/test-support/workspace_bin.rs`.
//!
//! The uplifted `target/<profile>/<name>` path disappears briefly whenever another Cargo
//! command runs against the same target directory. Spawning it directly
//! (`Command::cargo_bin` or the compile-time `CARGO_BIN_EXE_<name>` path) therefore fails
//! intermittently with `No such file or directory` under concurrent builds.

use hotsheet_sync::paths::canonicalize;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

include!("workspace_bin_policy/stable_snapshot.rs");

#[test]
fn hs2_nx2bab_snapshots_workspace_binaries_in_the_artifact_profile() {
    let binary = std::env::var_os("NEXTEST_BIN_EXE_hotsheet_cli")
        .or_else(|| std::env::var_os("CARGO_BIN_EXE_hotsheet-cli"))
        .map_or_else(
            || PathBuf::from(env!("CARGO_BIN_EXE_hotsheet-cli")),
            PathBuf::from,
        );
    let artifact_profile = canonicalize(binary.parent().unwrap()).unwrap();

    let snapshot = workspace_bin::path("hotsheet-cli");
    let snapshot_root = snapshot.parent().unwrap().parent().unwrap();
    assert_eq!(
        canonicalize(snapshot_root).unwrap(),
        artifact_profile.join("test-bin-snapshots")
    );

    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;

        assert_eq!(snapshot.metadata().unwrap().nlink(), 1);
    }
}

#[test]
fn hs2_j1fn6d_resolves_split_and_colocated_nextest_profiles() {
    let root = std::env::current_dir().unwrap();
    let profile = root.join("build/host/debug");
    let deps = profile.join("deps");
    let artifacts = root.join("artifacts/host/debug");
    let build_script_search = root.join("build/output");
    for candidate in [&artifacts, &profile] {
        let paths = std::env::join_paths([&build_script_search, candidate, &deps]).unwrap();
        assert_eq!(
            workspace_bin::artifact_profile_from_library_path(&deps, &paths).as_ref(),
            Some(candidate)
        );
    }
}

#[test]
fn hs2_j1fn6d_rejects_missing_mismatched_and_ambiguous_nextest_profiles() {
    let root = std::env::current_dir().unwrap();
    let deps = root.join("build/host/debug/deps");
    let other_deps = root.join("other/host/debug/deps");
    let artifacts = root.join("artifacts/host/debug");
    let unrelated = root.join("unrelated/host/debug");
    let release = root.join("artifacts/host/release");
    let invalid: &[&[&Path]] = &[
        &[],
        &[&deps],
        &[&artifacts, &other_deps],
        &[&deps, &artifacts],
        &[Path::new("relative/debug"), &deps],
        &[&release, &deps],
        &[&artifacts, &deps, &unrelated, &deps],
    ];
    for &entries in invalid {
        let paths = std::env::join_paths(entries).unwrap();
        assert_eq!(
            workspace_bin::artifact_profile_from_library_path(&deps, &paths),
            None,
            "{entries:?}"
        );
    }
    let examples = root.join("build/host/debug/examples");
    let paths = std::env::join_paths([&artifacts, &examples]).unwrap();
    assert_eq!(
        workspace_bin::artifact_profile_from_library_path(&examples, &paths),
        None
    );
}
