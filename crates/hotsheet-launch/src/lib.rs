//! Shared host bootstrap, setup, and Job process adapters.

pub mod external_launch;
pub mod job_control;
pub mod job_files;
pub mod job_monitor;
pub mod job_process;
pub mod job_reporting;
mod job_result_sources;
pub mod job_results;
pub mod owned_job;
pub mod setup;
pub mod sync_kick;

/// The embedded workspace revision recorded when a native process is launched.
pub fn build_revision() -> Option<&'static str> {
    option_env!("HOT_SHEET_BUILD_REVISION")
}
