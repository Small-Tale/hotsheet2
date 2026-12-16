//! HS2-74JG7Z: library crates log through `tracing`, never by printing (docs/12 §12.6).
//!
//! Inside the server, a library's `eprintln!` bypasses the structured log pipeline; inside the
//! CLI it prints even when the command's output is JSON. Production code under `crates/*/src`
//! therefore uses `tracing::warn!` (or another level) with identifying fields, and each binary
//! installs a stderr subscriber. Binary entry files (`src/main.rs`, `src/bin/`), test modules
//! and test files are out of scope, as are the files below, each with its reason. The allowlist
//! only shrinks.

use std::path::{Path, PathBuf};

/// Whole crates whose library is a command's user-facing output.
const COMMAND_OUTPUT_CRATES: &[(&str, &str)] = &[
    (
        "hotsheet-cli",
        "the CLI library renders command results and progress",
    ),
    ("test-support", "test fixtures only"),
];

/// Individual library files that print on purpose.
const ALLOWED_FILES: &[(&str, &str)] = &[
    (
        "hotsheet-launch/src/workspace_build.rs",
        "Cargo build-script directives must go to stdout",
    ),
    (
        "hotsheet-launch/src/sync_kick.rs",
        "the CLI's post-write sync messages are command output",
    ),
    (
        "hotsheet-coordination/src/coordination/wait.rs",
        "`coordination wait` progress is command output",
    ),
    (
        "hotsheet-terminals/src/broker.rs",
        "the broker process entrypoint reports its fatal error before exiting",
    ),
    (
        "hotsheet-extsync/src/plugin_dispatch.rs",
        "a ticket-source process entrypoint reports its fatal error before exiting",
    ),
];

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name != "bin" && name != "tests" && name != "target" && !name.starts_with('.') {
                rust_sources(&path, out);
            }
        } else if name.ends_with(".rs")
            && name != "main.rs"
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
        {
            out.push(path);
        }
    }
}

/// `text` with every inline `#[cfg(test)]` / `#[cfg(all(test, ...))]` module body removed.
fn without_test_modules(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("#[cfg(") {
        let attribute_end = rest[at..].find(']').map_or(rest.len(), |end| at + end + 1);
        let attribute = &rest[at..attribute_end];
        let after = rest[attribute_end..].trim_start();
        if !(attribute.contains("test") && after.starts_with("mod ")) {
            out.push_str(&rest[..attribute_end]);
            rest = &rest[attribute_end..];
            continue;
        }
        out.push_str(&rest[..at]);
        let body = rest.len() - after.len();
        let Some(open) = rest[body..].find(['{', ';']).map(|i| body + i) else {
            return out;
        };
        if rest.as_bytes()[open] == b';' {
            rest = &rest[open + 1..];
            continue;
        }
        let mut depth = 0usize;
        let mut close = rest.len();
        for (offset, ch) in rest[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = open + offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &rest[close..];
    }
    out.push_str(rest);
    out
}

/// Print macros in `text`, ignoring line comments. Built at runtime so this file never matches.
fn prints(text: &str) -> Vec<String> {
    let macros: Vec<String> = ["eprintln", "println", "eprint", "print", "dbg"]
        .iter()
        .map(|name| format!("{name}!("))
        .collect();
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter(|line| {
            macros.iter().any(|needle| {
                line.match_indices(needle.as_str()).any(|(at, _)| {
                    // `eprintln!(` also contains `println!(`; require a word boundary.
                    at == 0
                        || (!line.as_bytes()[at - 1].is_ascii_alphanumeric()
                            && line.as_bytes()[at - 1] != b'_')
                })
            })
        })
        .map(str::to_owned)
        .collect()
}

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn relative(crates: &Path, file: &Path) -> String {
    file.strip_prefix(crates)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

fn library_files(crates: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir()
            && !COMMAND_OUTPUT_CRATES
                .iter()
                .any(|(krate, _)| *krate == name)
        {
            rust_sources(&path.join("src"), &mut files);
        }
    }
    files
}

#[test]
fn hs2_74jg7z_library_crates_log_through_tracing_not_print_macros() {
    let crates = crates_dir();
    let files = library_files(&crates);
    assert!(
        files.len() > 100,
        "scanned too few sources: {}",
        files.len()
    );
    let mut offenders = Vec::new();
    for file in &files {
        let rel = relative(&crates, file);
        if ALLOWED_FILES.iter().any(|(allowed, _)| *allowed == rel) {
            continue;
        }
        let text = without_test_modules(&std::fs::read_to_string(file).unwrap());
        offenders.extend(
            prints(&text)
                .into_iter()
                .map(|line| format!("{rel}: {line}")),
        );
    }
    assert!(
        offenders.is_empty(),
        "log through tracing (tracing::warn! with id fields, never secrets), not print \
         macros, in library code (HS2-74JG7Z):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn hs2_74jg7z_every_allowed_file_still_prints() {
    let crates = crates_dir();
    let stale: Vec<&str> = ALLOWED_FILES
        .iter()
        .map(|(file, _)| *file)
        .filter(|file| {
            std::fs::read_to_string(crates.join(file))
                .map(|text| prints(&without_test_modules(&text)).is_empty())
                .unwrap_or(true)
        })
        .collect();
    assert!(
        stale.is_empty(),
        "remove allowlist entries that no longer print: {stale:?}"
    );
    for (krate, _) in COMMAND_OUTPUT_CRATES {
        assert!(crates.join(krate).is_dir(), "unknown crate {krate}");
    }
}

#[test]
fn hs2_74jg7z_print_detection_is_structural() {
    let source = "fn a() { tracing::warn!(error = %e, \"x\"); }\n\
                  // eprintln!(\"comment\")\n\
                  fn b() { eprintln!(\"real\"); }\n\
                  fn c() { my_println!(\"custom\"); }\n\
                  #[cfg(test)]\nmod tests { fn d() { println!(\"test\"); } }\n";
    let found = prints(&without_test_modules(source));
    assert_eq!(found, vec!["fn b() { eprintln!(\"real\"); }".to_owned()]);
}
