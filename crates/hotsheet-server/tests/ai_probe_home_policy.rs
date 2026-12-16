//! HS2-W6WTSE policy: a test that re-enables AI-tool probes for a spawned process must also
//! give it a fixture `HOME` and `CODEX_HOME`.
//!
//! The workspace test environment turns probes off (`HOTSHEET_AI_TOOL_PROBES=off`, HS2-7W3D7V)
//! so no test runs the developer's installed tools. A fixture that opts back in to probe its
//! own fake tool still gets the rest of the probing server: the provider-usage observer attaches
//! to an existing Codex app-server through `$CODEX_HOME` (else `~/.codex`) and reads the account,
//! and other tools read their state under `$HOME`. The graceful-shutdown fixture did exactly that
//! with the developer's real Codex daemon, and its watcher held the server's exit open.

use std::path::{Path, PathBuf};

/// The ways a spawned command opts back in to probes.
const OPT_INS: &[&str] = &[
    "env_remove(hotsheet_aitools::AI_TOOL_PROBES_ENV)",
    "env_remove(AI_TOOL_PROBES_ENV)",
    "env_remove(\"HOTSHEET_AI_TOOL_PROBES\")",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn hs2_w6wtse_a_spawned_process_with_probes_on_gets_a_fixture_home_and_codex_home() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    rust_files(crates, &mut files);
    assert!(files.len() > 100, "scanned only {} files", files.len());
    let this = Path::new(file!()).file_name().unwrap();
    let mut opted_in = 0;
    let mut offenders = Vec::new();
    for file in files {
        if file.file_name() == Some(this) {
            continue;
        }
        let source = std::fs::read_to_string(&file).unwrap();
        if !OPT_INS.iter().any(|opt_in| source.contains(opt_in)) {
            continue;
        }
        opted_in += 1;
        if !(source.contains(".env(\"HOME\"") && source.contains(".env(\"CODEX_HOME\"")) {
            offenders.push(file.strip_prefix(crates).unwrap().display().to_string());
        }
    }
    // The graceful-shutdown fixture opts in; if none does, this policy is checking nothing.
    assert!(
        opted_in > 0,
        "no test re-enables probes; retire this policy with its ticket"
    );
    assert!(
        offenders.is_empty(),
        "re-enabling AI-tool probes without a fixture HOME and CODEX_HOME reads the developer's \
         real tool state (HS2-W6WTSE): {offenders:?}"
    );
}
