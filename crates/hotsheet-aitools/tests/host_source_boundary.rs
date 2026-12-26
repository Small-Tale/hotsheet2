//! HS2-1EWG1G (the server and CLI half of HS2-WXBD02): the host binaries' production code
//! reaches the session-push mechanisms through the host's tool-neutral
//! `hotsheet_aitools::session_push` registry, which `hotsheet_ai_drive::install()` fills,
//! and the other `hotsheet_ai_drive::` items it still names are capped per file. The rest
//! moves under HS2-RR7J5R and HS2-THVXSE.
//!
//! Std-only, so the local gate compiles it with rustc alone whenever any crate changes
//! (`scripts/rust-workspace-policies.mjs`, HS2-ZC8BNC).

use std::collections::BTreeMap;
use std::path::Path;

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

/// `source` without its `#[cfg(test)] mod … { … }` blocks and comment lines: the production
/// code a host binary runs.
fn production_code(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("#[cfg(test)]\nmod ") {
        out.push_str(&rest[..start]);
        let block = &rest[start..];
        let line_end = block.find('\n').map_or(block.len(), |end| end + 1);
        let header_end = block[line_end..]
            .find('\n')
            .map_or(block.len(), |end| line_end + end);
        let Some(open) = block[..header_end].find('{') else {
            // `mod tests;`: the file module is scanned (or skipped) on its own.
            rest = &block[header_end..];
            continue;
        };
        let mut depth = 0usize;
        let mut end = block.len();
        for (index, byte) in block.bytes().enumerate().skip(open) {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = index + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &block[end..];
    }
    out.push_str(rest);
    out.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// HS2-1EWG1G: the server and CLI production code reaches the session-push mechanisms
/// through the host's tool-neutral `hotsheet_aitools::session_push` registry, and every
/// other `hotsheet_ai_drive::` item it still names is pinned here per file. A host binary
/// may always call `hotsheet_ai_drive::install()`, which registers the native fallback.
/// These counts only decrease; the follow-ups named beside each entry move the rest behind
/// plugin capabilities.
const AI_DRIVE_REFERENCES: &[(&str, usize)] = &[
    // HS2-RR7J5R: the readers, follows, Codex account readings and billing.
    ("hotsheet-cli/src/dispatch/claude_status_line.rs", 2),
    ("hotsheet-cli/src/dispatch/provider_billing.rs", 1),
    ("hotsheet-cli/src/dispatch/provider_usage.rs", 1),
    ("hotsheet-server/src/provider_billing.rs", 1),
    ("hotsheet-server/src/provider_usage.rs", 1),
    ("hotsheet-server/src/provider_usage/named_profiles.rs", 1),
    ("hotsheet-server/src/routes/terminals/claude_usage.rs", 3),
    ("hotsheet-server/src/routes/terminals/codex_watch.rs", 3),
    ("hotsheet-server/src/routes/terminals/provider_usage.rs", 1),
    ("hotsheet-server/src/routes/terminals/signals.rs", 1),
    // HS2-RR7J5R: the status-line profile check; HS2-THVXSE: the OpenCode v2 launch wrapper
    // and the Codex bootstrap choice.
    ("hotsheet-server/src/routes/terminals/launch.rs", 3),
    // HS2-THVXSE: the OpenCode v2 launch wrapper and the hook's session report.
    ("hotsheet-server/src/opencode_v2_terminal.rs", 1),
    ("hotsheet-server/src/routes/session_messages.rs", 1),
    ("hotsheet-cli/src/dispatch/setup.rs", 1),
];

/// The tool-neutral session-push contract `hotsheet_aitools::session_push` owns.
const SESSION_PUSH_CONTRACT: &[&str] = &[
    "LaunchWiring",
    "PushError",
    "PushLaunch",
    "PushMessage",
    "PushReceipt",
    "ReportedSession",
    "SessionPush",
    "allocate_loopback_port",
    "adapter_for",
    "adapter_for_reported",
    "is_reported",
    "is_reported_mechanism",
    "is_supported",
    "launch_wiring",
    "reported_needs_program",
];

/// The first contract item `code` reaches through `hotsheet_ai_drive::session_push`, or the
/// module itself imported whole.
fn contract_item_through_ai_drive(code: &str) -> Option<String> {
    const MODULE: &str = "hotsheet_ai_drive::session_push";
    for (start, _) in code.match_indices(MODULE) {
        let rest = &code[start + MODULE.len()..];
        if !rest.starts_with("::") {
            return Some(MODULE.to_string());
        }
        let path = &rest[..rest.find([';', '(', ')', '=']).unwrap_or(rest.len())];
        let words = path.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        if let Some(item) = words
            .into_iter()
            .find(|word| SESSION_PUSH_CONTRACT.contains(word) || *word == "self")
        {
            return Some(item.to_string());
        }
    }
    None
}

#[test]
fn hs2_1ewg1g_server_and_cli_name_no_ai_drive_item_but_install() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory");
    let mut counts = BTreeMap::new();
    for host in ["hotsheet-server", "hotsheet-cli"] {
        let mut files = Vec::new();
        rust_files(&crates.join(host).join("src"), Path::new(""), &mut files);
        for (path, source) in files {
            let file = path.rsplit('/').next().unwrap_or(&path);
            if file == "tests.rs" || file.ends_with("_tests.rs") || path.contains("tests/") {
                continue;
            }
            let code = production_code(&source);
            let path = format!("{host}/src/{path}");
            if let Some(item) = contract_item_through_ai_drive(&code) {
                panic!(
                    "{path} names the session-push contract item `{item}` through \
                     hotsheet-ai-drive; use hotsheet_aitools::session_push"
                );
            }
            let count = code.matches("hotsheet_ai_drive::").count()
                - code.matches("hotsheet_ai_drive::install()").count();
            if count > 0 {
                counts.insert(path, count);
            }
        }
    }
    let allowed: BTreeMap<_, _> = AI_DRIVE_REFERENCES
        .iter()
        .map(|(path, cap)| ((*path).to_string(), *cap))
        .collect();
    for (path, count) in &counts {
        let cap = allowed.get(path).copied().unwrap_or(0);
        assert!(
            *count <= cap,
            "{path} names {count} hotsheet_ai_drive items (cap {cap}); reach the tool-specific \
             code through a hotsheet_aitools capability registry instead (HS2-1EWG1G)"
        );
    }
    for (path, cap) in &allowed {
        let count = counts.get(path).copied().unwrap_or(0);
        assert_eq!(
            count, *cap,
            "{path} now names {count} hotsheet_ai_drive items: lower its cap to match"
        );
    }
}

#[test]
fn hs2_1ewg1g_production_code_drops_test_modules_and_comments() {
    let source = "use a;\n// hotsheet_ai_drive::x\n#[cfg(test)]\nmod tests {\n    fn f() { \
                  hotsheet_ai_drive::y(); }\n}\nfn g() { hotsheet_ai_drive::z(); }\n\
                  #[cfg(test)]\nmod named;\n";
    let code = production_code(source);
    assert_eq!(code.matches("hotsheet_ai_drive::").count(), 1, "{code}");
    assert!(code.contains("hotsheet_ai_drive::z()") && code.contains("use a;"));
}

#[test]
fn hs2_1ewg1g_the_contract_scan_tells_contract_items_from_tool_items() {
    let scan = contract_item_through_ai_drive;
    assert_eq!(
        scan("use hotsheet_ai_drive::session_push::{HttpPort, PushMessage};").as_deref(),
        Some("PushMessage")
    );
    assert_eq!(
        scan("fn f(p: &dyn hotsheet_ai_drive::session_push::SessionPush) {}").as_deref(),
        Some("SessionPush")
    );
    assert_eq!(
        scan("use hotsheet_ai_drive::session_push::{self, OpenCodeV2Push};").as_deref(),
        Some("self")
    );
    assert_eq!(
        scan("use hotsheet_ai_drive::session_push;").as_deref(),
        Some("hotsheet_ai_drive::session_push")
    );
    assert_eq!(
        scan("use hotsheet_ai_drive::session_push::{HttpPort, OpenCodeV2Push, UreqHttp};"),
        None
    );
    assert_eq!(
        scan("let m = hotsheet_ai_drive::session_push::OPENCODE_V2_HTTP.into();"),
        None
    );
}
