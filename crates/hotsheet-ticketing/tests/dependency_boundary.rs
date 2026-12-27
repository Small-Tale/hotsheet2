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

#[test]
fn hs2_fr0pae_ticketing_is_separable_from_plugins_and_terminals() {
    // Declared dependencies include every kind and target, without resolving
    // platform dependencies or activating features in this test process.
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
    let packages: BTreeMap<_, _> = metadata
        .packages
        .iter()
        .filter(|package| metadata.workspace_members.contains(&package.id))
        .map(|package| (package.name.as_str(), package))
        .collect();

    let mut pending = vec![packages["hotsheet-ticketing"]];
    let mut visited = BTreeSet::new();
    while let Some(package) = pending.pop() {
        if !visited.insert(package.name.as_str()) {
            continue;
        }
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            assert!(
                !name.starts_with("hotsheet-plugin")
                    && ![
                        "hotsheet-ai-drive",
                        "hotsheet-aitools",
                        "hotsheet-extsync",
                        "hotsheet-notify",
                        "hotsheet-notifiers",
                        "hotsheet-claim-backends",
                        "hotsheet-terminals",
                        "hotsheet-ticket-source-sdk",
                    ]
                    .contains(&name),
                "{} creates a dependency on {name}",
                package.name
            );
            if let Some(&next) = packages.get(name) {
                pending.push(next);
            }
        }
    }
}
