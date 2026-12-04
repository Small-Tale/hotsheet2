//! Stage a workspace binary into a test package directory (HS2-2Y677N).
//!
//! Installed-package tests place real workspace executables inside temporary package
//! directories. A plain copy of every executable for every test filled the Linux coverage
//! runner's disk: coverage-instrumented debug binaries there are hundreds of MB each, and
//! the tests run in parallel. On Linux the staged file is a hard link to the stable
//! snapshot, which costs no space. Elsewhere it is a copy: on macOS APFS clones it for free,
//! and hard links there risk the exec SIGKILL that `workspace_bin.rs` documents
//! (HS2-4TCTEW). A link that cannot be made (another filesystem) falls back to a copy.
//! Tests never write to a staged executable, so a link never changes the snapshot.

use std::path::Path;

/// Place `source` at `destination` as a hard link on Linux, or a copy.
pub fn stage(source: &Path, destination: &Path) -> std::io::Result<()> {
    if cfg!(target_os = "linux") && std::fs::hard_link(source, destination).is_ok() {
        return Ok(());
    }
    std::fs::copy(source, destination).map(|_| ())
}
