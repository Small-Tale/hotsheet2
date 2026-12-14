//! HS2-7Y771Q: keep an instrumented test child's profile in the runner's collection directory.

use std::ffi::OsString;
use std::path::PathBuf;

pub const ENV: &str = "LLVM_PROFILE_FILE";

/// Call before changing the child's working directory. Supply a fallback inside the owned fixture.
pub fn child_path(fallback: PathBuf) -> PathBuf {
    resolve_path(std::env::var_os(ENV), fallback)
}

pub fn resolve_path(configured: Option<OsString>, fallback: PathBuf) -> PathBuf {
    let path = configured
        .filter(|value| !value.is_empty())
        .map_or(fallback, PathBuf::from);
    std::path::absolute(path).expect("resolve the test runner's profile path")
}
