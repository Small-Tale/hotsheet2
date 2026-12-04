//! Compatibility path for the shared process boundary (HS2-WPFWS8).
pub(super) use hotsheet_cli::job_process::GuardedChild;
#[cfg(windows)]
pub(super) use hotsheet_cli::job_process::run_child;
