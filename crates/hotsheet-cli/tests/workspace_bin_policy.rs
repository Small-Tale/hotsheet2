//! HS2-4TCTEW policy: tests spawn workspace binaries only through the stable snapshot in
//! `crates/test-support/workspace_bin.rs`.
//!
//! The uplifted `target/<profile>/<name>` path disappears briefly whenever another Cargo
//! command runs against the same target directory. Spawning it directly
//! (`Command::cargo_bin` or the compile-time `CARGO_BIN_EXE_<name>` path) therefore fails
//! intermittently with `No such file or directory` under concurrent builds.

use hotsheet_sync::paths::canonicalize;
use std::path::{Path, PathBuf};

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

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

fn rust_sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn hs2_4tctew_tests_spawn_workspace_binaries_only_through_the_stable_snapshot() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let helper = crates.join("test-support/workspace_bin.rs");
    let this = Path::new(file!()).file_name().unwrap();
    // Assembled so this file does not match its own patterns.
    let banned = [concat!("cargo", "_bin("), concat!("CARGO_BIN", "_EXE")];
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let dir = entry.unwrap().path();
        if dir.is_dir() {
            rust_sources(&dir, &mut sources);
        }
    }
    assert!(
        sources.len() > 100,
        "the scan must see the workspace sources"
    );
    let offenders = sources
        .iter()
        .filter(|path| **path != helper && path.file_name() != Some(this))
        .filter(|path| !path.components().any(|part| part.as_os_str() == "target"))
        .filter(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            banned.iter().any(|pattern| text.contains(pattern))
        })
        .map(|path| path.strip_prefix(crates).unwrap().display().to_string())
        .collect::<Vec<_>>();
    assert!(
        offenders.is_empty(),
        "spawn workspace binaries with workspace_bin::path (HS2-4TCTEW), not directly: {offenders:?}"
    );
}
