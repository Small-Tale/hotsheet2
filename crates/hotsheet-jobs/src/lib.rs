//! Jobs (`docs/33-jobs.md`, HS2-GCHX8V): transient, machine-local records of long-running
//! work such as a test run, a project command, or a wait for CI. A Job is not a ticket.
//!
//! - [`Job`] is the snapshot: identity, kind, job key, status, weighted step tree, ETA,
//!   feed cursor, capabilities and an optional qualified ticket link.
//! - [`transition_allowed`] is the state machine of §33.2; every unlisted edge is refused.
//! - [`JobStore`] persists Jobs under `${HOTSHEET_HOME}/jobs/<checkout-id>/<ulid>/` and is
//!   safe to use from several processes at once.
//!
//! A producer creates a Job, takes a lease with [`JobStore::acquire`], and presents the
//! returned [`LeaseToken`] with every report. A token from an earlier lease generation is
//! refused, so a late message cannot overwrite a newer generation or an outcome. A Job
//! whose lease is not renewed reads as [`Liveness::Stalled`] and becomes `lost` when
//! [`JobStore::reconcile`] runs after the grace window.
//!
//! Watch Jobs are hosted by a [`Monitor`] (HS2-5TC1GQ): one process per machine home,
//! claimed through a [`MonitorSlot`], observing external operations through
//! [`WatchSource`] implementations.
//!
//! [`watch::PathWatcher`] is the platform file watcher every waiter shares: it registers
//! all of a waiter's paths before one start (HS2-N1QDZW). [`ChangeWaiter`] wraps it for
//! waits that only need to know that something changed.
//!
//! Nothing in the Job core reads the wall clock or a random source except through [`Clock`] and
//! [`IdSource`].

mod ancestry;
mod azure;
mod bitbucket;
mod buildkite;
mod checkout_storage;
mod ci;
mod circleci;
mod clock;
mod error;
mod feed;
mod fixture;
#[cfg(target_os = "macos")]
mod fsevent_stream;
/// HS2-9GGNQQ: the FSEvents round-trip pre-flight of the real-stream watcher tests.
#[cfg(test)]
#[path = "../../test-support/fsevents_preflight.rs"]
mod fsevents_preflight;
mod github;
mod gitlab;
mod in_process_stream;
#[cfg(target_os = "linux")]
mod inotify_tree;
mod jenkins;
mod lock;
mod model;
mod monitor;
mod pipelines;
mod probe;
#[cfg(any(target_os = "linux", target_os = "windows", test))]
mod root_plan;
#[cfg(target_os = "macos")]
mod root_watch;
#[cfg(target_os = "linux")]
mod root_watch_inotify;
#[cfg(target_os = "windows")]
mod root_watch_windows;
mod signal;
mod slot;
mod state;
mod steps;
mod store;
#[cfg(any(target_os = "linux", test))]
mod tree_plan;
/// HS2-6YGPF9: writers wake long-lived local waiters directly, beside their file events.
/// The channel lives in `hotsheet-sync` so the ticket store signals it too (HS2-WMTD66).
pub use hotsheet_sync::wake;
pub mod watch;

pub use ancestry::{HostRepository, RepositoryHosts, remote_host_path};
pub use azure::AzurePipelinesSource;
pub use bitbucket::BitbucketPipelinesSource;
pub use buildkite::BuildkiteSource;
pub use checkout_storage::{
    bound_checkout_storage_dir, checkout_storage_dir, prepare_checkout_storage_dir,
};
pub use ci::{
    CiArtifact, CiOutcome, CiRun, CiWatchOptions, GateReading, GateState, ci_outcome,
    ensure_ci_watch, find_ci_watch, gate_of, gate_state, retry_ci_watch, rewatch_ci,
    wait_for_gate_change,
};
pub use circleci::CircleciSource;
pub use clock::{Clock, IdSource, ManualClock, SequenceIds, SystemClock, UlidSource};
pub use error::JobError;
pub use feed::{
    FeedEntry, FeedGap, FeedLine, FeedPage, FeedStream, MAX_FEED_BATCH, MAX_FEED_LINE_BYTES,
    MAX_FEED_REPORT_BYTES, report_lines,
};
pub use fixture::{FIXTURE_KIND, FixtureWatchSource};
pub use github::{
    AZURE_PIPELINES_KIND, ApiMethod, ApiRequest, ApiResponse, ApiUnavailable,
    BITBUCKET_PIPELINES_KIND, BUILDKITE_KIND, CIRCLECI_KIND, CiProvider, CiTarget,
    GITHUB_ACTIONS_KIND, GITLAB_CI_KIND, GithubActionsSource, GithubApi, JENKINS_KIND, RunFloor,
    UNKNOWN_COMMIT_LIMIT_MS, repo_from_remote,
};
pub use gitlab::GitlabCiSource;
pub use jenkins::{JenkinsHistoryMode, JenkinsSource};
pub use model::{
    ActiveStatus, Capabilities, Eta, EtaSource, ExternalRef, FeedState, FinalStatus, Job, JobKind,
    JobView, Lease, LeaseToken, Liveness, MAX_TITLE, Outcome, PROJECT_COMMAND_KIND, ProducerFamily,
    RECORD_VERSION, Status, TicketLink, validate_checkout_identity,
};
pub use monitor::{
    CURRENT_STEP_KEY, CancelReply, GIVE_UP_AFTER_MS, GIVE_UP_AFTER_POLLS, Monitor, MonitorConfig,
    MonitorControl, MonitorExit, Observation, Observed, Poll, Tick, UNREACHABLE_POLLS_KEY,
    UNREACHABLE_REASON_KEY, UNREACHABLE_SINCE_KEY, Unreachable, WATCH_STATE_KEY, WATCH_UNREACHABLE,
    Wake, WatchError, WatchSource,
};
pub use pipelines::{
    MAX_PIPELINE_ENTRIES, PIPELINE_REPOSITORIES_FILE, PIPELINE_REPOSITORY_REFRESH_MS,
    PipelineRepositories, PipelineRepository,
};
pub use probe::{JournalProbe, NoProbe, OwnerProbe, OwnerState};
pub use signal::{ChangeWaiter, KeptWaiter};
pub use slot::{MonitorClaim, MonitorInfo, MonitorSlot, SlotState, ensure_monitor_running};
pub use state::{check_transition, transition_allowed};
pub use steps::{
    FlatStep, Progress, Step, StepStatus, rollup, step_progress, tree_from_flat, validate_steps,
};
pub use store::{
    Acquire, Change, JobStore, JobUpdate, Listing, MAX_PENDING_RESULTS, MIN_HISTORY_SAMPLES,
    NewJob, ProgressReport, RESULT_RECORD_VERSION, Reconciled, ResultDelivery, ResultFailure,
    ResultSkip, ResultSummary, StepCounts, StoreConfig, Unreadable, duration_text,
    stopped_watching_outcome,
};
