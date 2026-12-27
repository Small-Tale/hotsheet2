//! HS2-WXBD02 (conventions as code for HS2-FR0PAE): the AI-tool host crate carries no tool-
//! or provider-specific behavior. That code lives in the first-party `hotsheet-ai-drive`
//! plugin crate (HS2-45SNE9), which the plugin executable and the host binaries link.
//!
//! - `hotsheet-aitools` reaches no tool- or provider-specific crate through any dependency
//!   kind or target.
//! - Only the pinned host binaries' crates link `hotsheet-ai-drive`, and only to call its
//!   `install()`, which registers its transports and mechanisms as the native fallback
//!   (HS2-1EWG1G, HS2-THVXSE).
//! - No module, file or binary of `hotsheet-aitools` is named for a tool or provider, and
//!   items named for one are capped per file until HS2-HSPDJM moves them.
//! - The server and CLI side of the boundary is `host_source_boundary.rs` (HS2-1EWG1G).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

/// Tool and provider names a host module or item must not carry.
const TOOL_NAMES: &[&str] = &[
    "claude",
    "codex",
    "anthropic",
    "openai",
    "antigravity",
    "opencode",
    "gemini",
    "agy",
];

/// Workspace crates with tool- or provider-specific behavior.
const TOOL_CRATES: &[&str] = &[
    "hotsheet-ai-drive",
    "hotsheet-extsync",
    "hotsheet-ticket-source-sdk",
];

/// The crates that may link `hotsheet-ai-drive` directly. A new edge must be added here
/// deliberately, with its reason.
const AI_DRIVE_DEPENDENTS: &[&str] = &[
    // The CLI and the server only call its `install()`, which registers its transports,
    // session-push mechanisms (with the supervised launch, startup adapter and session
    // report, HS2-THVXSE), billing clients, status-line reader, session follows and account
    // readings as the FDNC72 native fallback; `host_source_boundary.rs` pins that.
    "hotsheet-cli",
    "hotsheet-server",
];

/// Items named for a tool or provider that remain in host modules whose names are generic,
/// per file. These counts only decrease; HS2-HSPDJM moves the rest.
const TOOL_NAMED_ITEMS: &[(&str, usize)] = &[
    ("acp.rs", 1),
    ("drive.rs", 1),
    ("launch_safety.rs", 1),
    ("probe.rs", 1),
    ("provider_usage.rs", 11),
    ("spawn.rs", 2),
    ("tool_progress.rs", 5),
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

fn names_a_tool(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    TOOL_NAMES.iter().any(|tool| name.contains(tool))
}

#[test]
fn hs2_wxbd02_aitools_reaches_no_tool_or_provider_crate() {
    let packages = workspace_packages();
    let by_name: BTreeMap<_, _> = packages
        .iter()
        .map(|package| (package.name.as_str(), package))
        .collect();
    assert!(
        by_name.contains_key("hotsheet-ai-drive"),
        "the plugin crate this policy guards is a workspace member"
    );

    let mut pending = vec![by_name["hotsheet-aitools"]];
    let mut visited = BTreeSet::new();
    while let Some(package) = pending.pop() {
        if !visited.insert(package.name.as_str()) {
            continue;
        }
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            assert!(
                !TOOL_CRATES.contains(&name),
                "hotsheet-aitools reaches {name} through {}",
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
                .any(|dependency| dependency.name == "hotsheet-ai-drive")
        })
        .map(|package| package.name.as_str())
        .collect();
    assert_eq!(
        dependents,
        AI_DRIVE_DEPENDENTS.iter().copied().collect::<BTreeSet<_>>(),
        "only the pinned host binaries' crates link hotsheet-ai-drive"
    );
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

/// The names of `fn`, type, constant and module declarations in `source`, before its unit
/// test module.
fn declared_names(source: &str) -> Vec<&str> {
    let production = source
        .find("#[cfg(test)]\nmod ")
        .map_or(source, |end| &source[..end]);
    let mut names = Vec::new();
    for line in production.lines() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let mut words = line.split_whitespace();
        while let Some(word) = words.next() {
            if matches!(
                word,
                "fn" | "struct" | "enum" | "trait" | "const" | "static" | "type" | "mod"
            ) && let Some(next) = words.next()
            {
                let end = next
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(next.len());
                if end > 0 {
                    names.push(&next[..end]);
                }
            }
        }
    }
    names
}

#[test]
fn hs2_wxbd02_aitools_has_no_tool_or_provider_modules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("read manifest");
    assert!(
        !manifest.contains("[[bin]]") && !root.join("src/bin").exists(),
        "the ai_drive plugin executable is built by hotsheet-ai-drive, not the host crate"
    );

    let mut files = Vec::new();
    rust_files(&root.join("src"), Path::new(""), &mut files);
    let mut named = BTreeMap::new();
    for (path, source) in &files {
        assert!(
            !names_a_tool(path),
            "{path} is a tool- or provider-specific module; it belongs in hotsheet-ai-drive"
        );
        for line in source.lines() {
            let line = line.trim_start();
            let declared = line
                .strip_prefix("pub mod ")
                .or_else(|| line.strip_prefix("mod "));
            if let Some(module) = declared {
                assert!(
                    !names_a_tool(module),
                    "{path} declares the tool- or provider-specific module `{module}`"
                );
            }
        }
        let file = path.rsplit('/').next().unwrap_or(path);
        if file == "tests.rs" || file.ends_with("_tests.rs") || path.contains("/tests/") {
            continue;
        }
        let count = declared_names(source)
            .into_iter()
            .filter(|name| names_a_tool(name))
            .count();
        if count > 0 {
            named.insert(path.as_str(), count);
        }
    }
    let allowed: BTreeMap<_, _> = TOOL_NAMED_ITEMS.iter().copied().collect();
    for (path, count) in &named {
        let cap = allowed.get(path).copied().unwrap_or(0);
        assert!(
            *count <= cap,
            "{path} declares {count} tool- or provider-named items (cap {cap}); move them to \
             hotsheet-ai-drive (HS2-HSPDJM)"
        );
    }
    for (path, cap) in &allowed {
        let count = named.get(path).copied().unwrap_or(0);
        assert_eq!(
            count, *cap,
            "{path} now declares {count} tool- or provider-named items: lower its cap to match"
        );
    }
}
