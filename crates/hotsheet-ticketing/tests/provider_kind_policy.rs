//! HS2-ADTBCY: production code never branches on a built-in ticket-provider name.
//!
//! Connection records keep the provider as a string, and comparing it to `"git"`,
//! `"github"`, `"gitlab"`, or `"jira"` compiles even when misspelled; adding a provider then
//! means hunting through every crate. Code asks for a `ProviderKind` or a capability on
//! `ProviderIdentity` instead, and only `hotsheet-ticketing/src/provider_kind.rs` spells the
//! names. This source scan keeps it that way across every crate's production code.

use std::path::{Path, PathBuf};

const PROVIDER_NAMES: [&str; 4] = ["git", "github", "gitlab", "jira"];

/// Files where one of the names means something other than a ticket provider.
const UNRELATED: [(&str, &str); 2] = [
    (
        "crates/hotsheet-jobs/src/circleci.rs",
        "`github` is a CircleCI VCS slug",
    ),
    (
        "crates/hotsheet-orchestration/src/orchestration/hosted_gates.rs",
        "`github` is a hosted CI gate vendor",
    ),
];

const DEFINITION: &str = "crates/hotsheet-ticketing/src/provider_kind.rs";

fn forbidden() -> Vec<String> {
    PROVIDER_NAMES
        .iter()
        .flat_map(|name| {
            [
                format!("== \"{name}\""),
                format!("!= \"{name}\""),
                format!("\"{name}\" =="),
                format!("\"{name}\" !="),
                format!("\"{name}\" =>"),
                format!("\"{name}\" |"),
                format!("| \"{name}\""),
                format!("== Some(\"{name}\")"),
                format!("!= Some(\"{name}\")"),
            ]
        })
        .collect()
}

fn violations_in(text: &str, patterns: &[String]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut previous = "";
    for (index, line) in text.lines().enumerate() {
        // The trailing inline test module may spell provider names freely.
        if previous.trim_start().starts_with("#[cfg(test)]")
            && line.starts_with("mod ")
            && line.trim_end().ends_with('{')
        {
            break;
        }
        previous = line;
        // `git` is also a URL scheme (`url.scheme()`), unrelated to ticket providers.
        if line.trim_start().starts_with("//") || line.contains(".scheme()") {
            continue;
        }
        if let Some(pattern) = patterns.iter().find(|p| line.contains(p.as_str())) {
            out.push((index + 1, pattern.clone()));
        }
    }
    out
}

#[test]
fn hs2_adtbcy_no_provider_name_comparisons() {
    let root = workspace_root();
    let patterns = forbidden();
    let mut violations = Vec::new();
    for file in rust_sources(&root.join("crates")) {
        let relative = file
            .strip_prefix(&root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if relative == DEFINITION
            || UNRELATED.iter().any(|(path, _)| *path == relative)
            || is_test_path(&file)
        {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        for (line, pattern) in violations_in(&text, &patterns) {
            violations.push(format!("{relative}:{line}: `{pattern}`"));
        }
    }
    assert!(
        violations.is_empty(),
        "compare a ProviderKind or ask a ProviderIdentity capability instead of a provider \
         name (HS2-ADTBCY):\n  {}",
        violations.join("\n  ")
    );
}

#[test]
fn hs2_adtbcy_unrelated_exceptions_still_exist() {
    let root = workspace_root();
    for (path, reason) in UNRELATED {
        assert!(
            root.join(path).is_file(),
            "{path} ({reason}) is gone; drop its exception"
        );
    }
}

#[test]
fn hs2_adtbcy_the_scan_catches_comparisons_and_match_arms() {
    let patterns = forbidden();
    let offending = "fn f(s: &TicketSource) -> bool {\n    s.provider == \"git\"\n}\n\
                     fn g(p: &str) -> u8 {\n    match p {\n        \"jira\" => 1,\n        \
                     \"github\" | \"gitlab\" => 2,\n        _ => 0,\n    }\n}\n\
                     fn h(p: Option<&str>) -> bool {\n    p != Some(\"github\")\n}\n";
    let lines: Vec<usize> = violations_in(offending, &patterns)
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    assert_eq!(lines, vec![2, 6, 7, 12]);
    let clean = "// s.provider == \"git\" in a comment\nlet x = 1;\n\
                 let ok = matches!(url.scheme(), \"https\" | \"git\");\n\
                 #[cfg(test)]\nmod tests {\n    fn t() { assert!(p == \"git\"); }\n}\n";
    assert!(violations_in(clean, &patterns).is_empty());
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn is_test_path(file: &Path) -> bool {
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || file.components().any(|c| {
            let part = c.as_os_str().to_string_lossy();
            part == "tests" || part.ends_with("_tests")
        })
}

fn rust_sources(crates_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(crate_dirs) = std::fs::read_dir(crates_dir) else {
        return out;
    };
    for entry in crate_dirs.flatten() {
        collect_rs(&entry.path().join("src"), &mut out);
    }
    out.sort();
    out
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}
