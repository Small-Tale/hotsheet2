//! HS2-WXBD02 (conventions as code for HS2-FR0PAE): the notify host crate carries no
//! notifier-provider-specific behavior. That code lives in the first-party
//! `hotsheet-notifiers` plugin crate (HS2-PT5ZYX), which `hs-notifier` and the host
//! binaries link. This mirrors `crates/hotsheet-aitools/tests/host_boundary.rs`.
//!
//! - `hotsheet-notify` reaches no provider-specific crate through any dependency kind or
//!   target: not `hotsheet-notifiers`, not another plugin crate, not an SMTP client.
//! - Only the pinned host binaries' crates link `hotsheet-notifiers`, and each of their
//!   entry points registers the built-ins with `hotsheet_notifiers::install()`.
//! - No module, file, binary or packaged manifest of `hotsheet-notify` is named for a
//!   provider, and provider-named items are capped per file.
//!
//! **Remote-change exemption.** The inbound remote-change adapters for Ably and GitHub
//! (`src/remote_change/ably.rs`, `src/remote_change/github.rs`, docs/37) are provider
//! specific but stay in this crate. docs/38 §38.2 defers a remote-change plugin capability,
//! so they have no plugin boundary to move behind yet. They are pinned by name in
//! [`REMOTE_CHANGE_ADAPTERS`]: the list only shrinks, and HS2-XRF6N7 moves them once the
//! capability exists.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

/// Provider names a notify host module or item must not carry.
const PROVIDER_NAMES: &[&str] = &[
    "speak", "ntfy", "email", "smtp", "webhook", "slack", "teams", "twilio", "ably", "github",
];

/// Crates with provider-specific behavior that the notify host must not reach.
const PROVIDER_CRATES: &[&str] = &[
    "hotsheet-notifiers",
    "hotsheet-ai-drive",
    "hotsheet-extsync",
    "hotsheet-ticket-source-sdk",
    // The SMTP client of the email notifier.
    "lettre",
];

/// The crates that may link `hotsheet-notifiers` directly, with the entry points that must
/// call `hotsheet_notifiers::install()`. A new edge must be added here deliberately, with
/// its reason.
const NOTIFIERS_DEPENDENTS: &[(&str, &[&str])] = &[
    // The CLI's notify commands, serverless watchers and starvation notices.
    ("hotsheet-cli", &["src/main.rs"]),
    // The standalone server, and every embedded one through `AppState::with_index`.
    ("hotsheet-server", &["src/main.rs", "src/lib.rs"]),
    // The MCP server's serverless watch.
    ("hotsheet-mcp", &["src/main.rs"]),
];

/// The remote-change adapters exempt from the module and item checks (see the module
/// documentation). This list only shrinks.
const REMOTE_CHANGE_ADAPTERS: &[&str] = &["remote_change/ably.rs", "remote_change/github.rs"];

/// Items named for a provider that remain in host modules whose names are generic, per
/// file. These counts only decrease.
const PROVIDER_NAMED_ITEMS: &[(&str, usize)] = &[];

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

fn names_a_provider(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    PROVIDER_NAMES
        .iter()
        .any(|provider| name.contains(provider))
}

#[test]
fn hs2_wxbd02_notify_reaches_no_provider_crate() {
    let packages = workspace_packages();
    let by_name: BTreeMap<_, _> = packages
        .iter()
        .map(|package| (package.name.as_str(), package))
        .collect();
    assert!(
        by_name.contains_key("hotsheet-notifiers"),
        "the plugin crate this policy guards is a workspace member"
    );

    let mut pending = vec![by_name["hotsheet-notify"]];
    let mut visited = BTreeSet::new();
    while let Some(package) = pending.pop() {
        if !visited.insert(package.name.as_str()) {
            continue;
        }
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            assert!(
                !PROVIDER_CRATES.contains(&name),
                "hotsheet-notify reaches {name} through {}",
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
                .any(|dependency| dependency.name == "hotsheet-notifiers")
        })
        .map(|package| package.name.as_str())
        .collect();
    assert_eq!(
        dependents,
        NOTIFIERS_DEPENDENTS
            .iter()
            .map(|(name, _)| *name)
            .collect::<BTreeSet<_>>(),
        "only the pinned host binaries' crates link hotsheet-notifiers"
    );
    for (name, entry_points) in NOTIFIERS_DEPENDENTS {
        let root = Path::new(&by_name[name].manifest_path)
            .parent()
            .expect("crate directory");
        for entry in *entry_points {
            let source = std::fs::read_to_string(root.join(entry)).expect("read entry point");
            assert!(
                source.contains("hotsheet_notifiers::install();"),
                "{name}/{entry} must register the first-party notifiers with \
                 hotsheet_notifiers::install(), or its registries list none"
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

/// Whether `module`, declared in `path`, is one of the exempt remote-change adapters.
fn exempt_module(path: &str, module: &str) -> bool {
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let module = module.trim_end_matches(';');
    REMOTE_CHANGE_ADAPTERS.contains(&format!("{dir}/{module}.rs").as_str())
}

#[test]
fn hs2_wxbd02_notify_has_no_provider_modules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("read manifest");
    assert!(
        !manifest.contains("[[bin]]") && !root.join("src/bin").exists(),
        "the notifier plugin executable is built by hotsheet-notifiers, not the host crate"
    );
    assert!(
        !root.join("bundled").exists(),
        "the packaged notifiers manifest lives in hotsheet-notifiers"
    );

    let mut files = Vec::new();
    rust_files(&root.join("src"), Path::new(""), &mut files);
    let paths: BTreeSet<_> = files.iter().map(|(path, _)| path.as_str()).collect();
    for adapter in REMOTE_CHANGE_ADAPTERS {
        assert!(
            paths.contains(adapter),
            "{adapter} has moved: remove it from REMOTE_CHANGE_ADAPTERS"
        );
    }
    let mut named = BTreeMap::new();
    for (path, source) in &files {
        if REMOTE_CHANGE_ADAPTERS.contains(&path.as_str()) {
            continue;
        }
        assert!(
            !names_a_provider(path),
            "{path} is a provider-specific module; it belongs in hotsheet-notifiers"
        );
        for line in source.lines() {
            let line = line.trim_start();
            let declared = line
                .strip_prefix("pub mod ")
                .or_else(|| line.strip_prefix("mod "));
            if let Some(module) = declared {
                assert!(
                    !names_a_provider(module) || exempt_module(path, module),
                    "{path} declares the provider-specific module `{module}`"
                );
            }
        }
        let file = path.rsplit('/').next().unwrap_or(path);
        if file == "tests.rs" || file.ends_with("_tests.rs") || path.contains("/tests/") {
            continue;
        }
        let count = declared_names(source)
            .into_iter()
            .filter(|name| names_a_provider(name) && !exempt_module(path, name))
            .count();
        if count > 0 {
            named.insert(path.as_str(), count);
        }
    }
    let allowed: BTreeMap<_, _> = PROVIDER_NAMED_ITEMS.iter().copied().collect();
    for (path, count) in &named {
        let cap = allowed.get(path).copied().unwrap_or(0);
        assert!(
            *count <= cap,
            "{path} declares {count} provider-named items (cap {cap}); move them to \
             hotsheet-notifiers"
        );
    }
    for (path, cap) in &allowed {
        let count = named.get(path).copied().unwrap_or(0);
        assert_eq!(
            count, *cap,
            "{path} now declares {count} provider-named items: lower its cap to match"
        );
    }
}
