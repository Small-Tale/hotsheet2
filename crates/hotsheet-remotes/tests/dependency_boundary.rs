use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use serde::Deserialize;

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: BTreeSet<String>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
}

fn workspace_metadata() -> Metadata {
    // Declared dependencies cover build, dev, optional, and target-specific
    // edges without compiling or resolving platform dependencies.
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
    serde_json::from_slice(&output.stdout).expect("parse Cargo metadata")
}

#[test]
fn hs2_nsa1v8_remotes_declares_no_upward_workspace_dependencies() {
    let metadata = workspace_metadata();
    let packages: BTreeMap<_, _> = metadata
        .packages
        .iter()
        .filter(|package| metadata.workspace_members.contains(&package.id))
        .map(|package| (package.name.as_str(), package))
        .collect();
    let remotes = packages["hotsheet-remotes"];
    let direct: BTreeSet<_> = remotes
        .dependencies
        .iter()
        .map(|dependency| dependency.name.as_str())
        .filter(|name| name.starts_with("hotsheet-") || packages.contains_key(name))
        .collect();
    assert_eq!(
        direct,
        BTreeSet::from([
            "hotsheet-http",
            "hotsheet-process-journal",
            "hotsheet-sync",
            "hotsheet-ticketing",
            "hotsheet-tls",
        ])
    );

    let mut pending = vec![remotes];
    let mut visited = BTreeSet::new();
    while let Some(package) = pending.pop() {
        if !visited.insert(package.name.as_str()) {
            continue;
        }
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            assert!(
                !["hotsheet-cli", "hotsheet-server", "hotsheet-mcp"].contains(&name),
                "{} creates an upward dependency on {name}",
                package.name
            );
            if let Some(&next) = packages.get(name) {
                pending.push(next);
            }
        }
    }
}

#[test]
fn hs2_jk8z75_no_workspace_package_depends_on_the_cli() {
    let metadata = workspace_metadata();
    let cli_dependents: Vec<_> = metadata
        .packages
        .iter()
        .filter(|package| metadata.workspace_members.contains(&package.id))
        .filter(|package| {
            package
                .dependencies
                .iter()
                .any(|dependency| dependency.name == "hotsheet-cli")
        })
        .map(|package| &package.name)
        .collect();
    assert!(
        cli_dependents.is_empty(),
        "workspace consumers must import the shared workflow libraries: {cli_dependents:?}"
    );
}
