//! HS2-4B8S1X (conventions as code, docs/38 §38.6 "one supervisor"): the claim host crate
//! never starts a claim-backend plugin process itself. A v1 claim-backend command runs
//! either in the first-party bridge `hs-claim-backend` under the plugin supervisor
//! (`hotsheet-plugin-host`), or as the in-process fallback through the runner the first-party
//! crate `hotsheet-claim-backends` installs. This mirrors
//! `crates/hotsheet-notify/tests/host_boundary.rs` (HS2-WXBD02).
//!
//! - `hotsheet-resource-claims` reaches no plugin crate through any dependency kind or
//!   target, and does not link the process-tree crate (`hotsheet-process-journal`) directly.
//! - Only the pinned host binaries' crates link `hotsheet-claim-backends`, and each of their
//!   entry points installs the in-process runner with `hotsheet_claim_backends::install()`.
//! - The host crate builds no binary and ships no packaged manifest, and no production
//!   source of it names a process-spawning API.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

/// Plugin crates the claim host must not reach, directly or through another crate.
const PLUGIN_CRATES: &[&str] = &[
    "hotsheet-claim-backends",
    "hotsheet-notifiers",
    "hotsheet-ai-drive",
    "hotsheet-extsync",
    "hotsheet-ticket-source-sdk",
];

/// Crates the claim host must not depend on directly: the process-tree machinery a v1 run
/// needs belongs to `hotsheet-claim-backends` (the supervisor reaches it through
/// `hotsheet-plugin-host`).
const DIRECT_FORBIDDEN: &[&str] = &["hotsheet-process-journal"];

/// The crates that may link `hotsheet-claim-backends` directly, with the entry points that
/// must call `hotsheet_claim_backends::install()`. A new edge must be added here
/// deliberately, with its reason.
const CLAIM_BACKENDS_DEPENDENTS: &[(&str, &[&str])] = &[
    // The CLI's resource and ticket claim commands.
    ("hotsheet-cli", &["src/main.rs"]),
    // The standalone server, and every embedded one through `AppState::with_index`.
    ("hotsheet-server", &["src/main.rs", "src/lib.rs"]),
    // The MCP server's claim tools.
    ("hotsheet-mcp", &["src/main.rs"]),
];

/// Source text that starts or shapes a child process. None of it may appear in the host
/// crate's production code.
const SPAWN_APIS: &[&str] = &[
    "std::process",
    "process::Command",
    "Command::new(",
    "CommandExt",
    "process_group(",
    "posix_spawn",
    "hotsheet_process_journal",
    "tree_job",
    "group_kill",
];

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: BTreeSet<String>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
}

fn workspace_packages() -> Vec<Package> {
    // Declared dependencies include every kind and target, without resolving platform
    // dependencies or activating features in this test process.
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--offline",
            "--no-deps",
        ])
        .output()
        .expect("run Cargo workspace metadata");
    assert!(
        output.status.success(),
        "Cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Metadata = serde_json::from_slice(&output.stdout).expect("parse Cargo metadata");
    metadata
        .packages
        .into_iter()
        .filter(|package| metadata.workspace_members.contains(&package.id))
        .collect()
}

#[test]
fn hs2_4b8s1x_resource_claims_reaches_no_plugin_crate() {
    let packages = workspace_packages();
    let by_name: BTreeMap<_, _> = packages
        .iter()
        .map(|package| (package.name.as_str(), package))
        .collect();
    assert!(
        by_name.contains_key("hotsheet-claim-backends"),
        "the plugin crate this policy guards is a workspace member"
    );

    let host = by_name["hotsheet-resource-claims"];
    for dependency in &host.dependencies {
        assert!(
            !DIRECT_FORBIDDEN.contains(&dependency.name.as_str()),
            "hotsheet-resource-claims depends on {} directly; process trees belong to \
             hotsheet-claim-backends",
            dependency.name
        );
    }
    let mut pending = vec![host];
    let mut visited = BTreeSet::new();
    while let Some(package) = pending.pop() {
        if !visited.insert(package.name.as_str()) {
            continue;
        }
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            assert!(
                !PLUGIN_CRATES.contains(&name),
                "hotsheet-resource-claims reaches {name} through {}",
                package.name
            );
            if let Some(&next) = by_name.get(name) {
                pending.push(next);
            }
        }
    }

    let dependents: BTreeSet<_> = packages
        .iter()
        .filter(|package| {
            package
                .dependencies
                .iter()
                .any(|dependency| dependency.name == "hotsheet-claim-backends")
        })
        .map(|package| package.name.as_str())
        .collect();
    assert_eq!(
        dependents,
        CLAIM_BACKENDS_DEPENDENTS
            .iter()
            .map(|(name, _)| *name)
            .collect::<BTreeSet<_>>(),
        "only the pinned host binaries' crates link hotsheet-claim-backends"
    );
    for (name, entry_points) in CLAIM_BACKENDS_DEPENDENTS {
        let root = Path::new(&by_name[name].manifest_path)
            .parent()
            .expect("crate directory");
        for entry in *entry_points {
            let source = std::fs::read_to_string(root.join(entry)).expect("read entry point");
            assert!(
                source.contains("hotsheet_claim_backends::install();"),
                "{name}/{entry} must install the in-process v1 claim-backend runner with \
                 hotsheet_claim_backends::install(), or a v1 backend the packaged bridge \
                 does not admit cannot run"
            );
        }
    }
}

/// Every `.rs` file under `dir`, relative to it.
fn rust_files(dir: &Path, prefix: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("read source directory") {
        let entry = entry.expect("read source entry");
        let path = entry.path();
        let relative = prefix.join(entry.file_name());
        if path.is_dir() {
            rust_files(&path, &relative, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let source = std::fs::read_to_string(&path).expect("read source file");
            out.push((relative.to_string_lossy().replace('\\', "/"), source));
        }
    }
}

/// `source` before its unit test module, with line comments removed.
fn production_code(source: &str) -> String {
    let production = source
        .find("#[cfg(test)]\nmod ")
        .or_else(|| source.find("#[cfg(all(test"))
        .map_or(source, |end| &source[..end]);
    production
        .lines()
        .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn hs2_4b8s1x_resource_claims_starts_no_process() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("read manifest");
    assert!(
        !manifest.contains("[[bin]]") && !root.join("src/bin").exists(),
        "the claim_backend bridge executable is built by hotsheet-claim-backends, not the \
         host crate"
    );
    assert!(
        !root.join("bundled").exists(),
        "the packaged claim-backends manifest lives in hotsheet-claim-backends"
    );
    for moved in ["src/external/runner.rs", "src/external/run_guard.rs"] {
        assert!(
            !root.join(moved).exists(),
            "{moved} starts processes; it belongs in hotsheet-claim-backends"
        );
    }

    let mut files = Vec::new();
    rust_files(&root.join("src"), Path::new(""), &mut files);
    assert!(!files.is_empty(), "the host crate's sources were read");
    for (path, source) in &files {
        let file = path.rsplit('/').next().unwrap_or(path);
        if file == "tests.rs" || file.ends_with("_tests.rs") {
            continue;
        }
        let code = production_code(source);
        for api in SPAWN_APIS {
            assert!(
                !code.contains(api),
                "src/{path} uses `{api}`: the claim host starts no process; a v1 run belongs \
                 in hotsheet-claim-backends"
            );
        }
    }
}
