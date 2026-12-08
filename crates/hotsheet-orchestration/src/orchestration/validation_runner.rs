//! HS2-M7EV18: a hosted validation step runs in a detached runner process, so it
//! finishes and is collected after the hosting process restarts.
//!
//! The hosting process (the server, or a CLI host) accepts the execution in the
//! machine's hosted-validation registry (HS2-7BTV98), writes the step's launch to a
//! private spec file, and starts `hotsheet-cli orchestration step-runner` detached in
//! its own process group. The runner claims the spec once (an atomic rename, so a
//! second runner of the same id runs nothing), runs the step, and records how it ended
//! in the registry: the registry is the runner's outcome file. Any host process of the
//! machine answers from it. While the step runs, the registry names the runner and the
//! step's process group by pid and start time (HS2-HTS89S), which is how a host tells a
//! running step from one whose runner died (`execution_lost`). A cancel leaves a marker
//! the runner waits on with a file watcher. Nothing polls a provider or a peer.
//!
//! The registry stays the one never-run-twice record. HS2-BWAPSX: each runner is also
//! shown among the machine's Jobs (docs/33) as an owned Job of kind `validation-step`
//! under the hosted checkout, keyed by its execution id, which mirrors its state: running
//! under a renewed lease while the step runs, then succeeded, failed or cancelled with
//! codes and numbers only. A runner that dies stops renewing, so its Job reads stalled
//! and then lost, as any owned Job whose producer is gone.
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hotsheet_ticketing::orchestration::{
    ExecutionEnd, ExecutionOutcome, HostedValidationKnown, HostedValidationRegistry, StepProcess,
    valid_identifier,
};
use serde::{Deserialize, Serialize};

use super::step_process::process_started;
use super::*;

/// HS2-H1CSSN: how often a runner whose platform file watcher could not start looks
/// for its cancel marker (a local file check, never a request). The runner is its own
/// process, so it has no runtime to stop it; the step's end does.
const CANCEL_RECHECK: Duration = Duration::from_secs(1);

/// The directory under a machine home that holds pending step launches.
pub const VALIDATION_STEPS_DIRECTORY: &str = "orchestration-validation-steps";

/// One step's launch, written by the host and claimed by its runner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StepSpec {
    pub checkout_id: String,
    pub execution_id: String,
    pub root: PathBuf,
    pub program: String,
    pub args: Vec<String>,
    pub timeout_seconds: u32,
    pub started_at_ms: u64,
    pub output_limit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retain: Option<PathBuf>,
    /// HS2-G3VAK4: a checkout made for this execution, removed when it ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<Worktree>,
    /// HS2-BWAPSX: the title the runner's Job shows; ids and plain words only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// HS2-X6Q8ZJ: this runner's exact parent-journaled launch, never a PID lookup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_id: Option<String>,
}

/// HS2-BWAPSX: the Job kind of a detached runner.
pub const RUNNER_JOB_KIND: &str = "validation-step";

/// The machine's Job that mirrors one runner while it runs.
struct RunnerJob {
    store: hotsheet_jobs::JobStore,
    checkout_id: String,
    job_id: String,
    token: hotsheet_jobs::LeaseToken,
    stop: std::sync::mpsc::Sender<()>,
    heartbeat: Option<std::thread::JoinHandle<()>>,
}

struct RunnerJobHeartbeat {
    store: hotsheet_jobs::JobStore,
    registry: HostedValidationRegistry,
    checkout_id: String,
    execution_id: String,
    job_id: String,
    token: hotsheet_jobs::LeaseToken,
    failures: u64,
}

impl RunnerJobHeartbeat {
    fn renew(&mut self) -> Result<hotsheet_jobs::Job, hotsheet_jobs::JobError> {
        use hotsheet_jobs::JobError;

        let renewed = self
            .store
            .renew(&self.checkout_id, &self.job_id, &self.token);
        if let Err(error) = &renewed {
            let code = match error {
                JobError::StaleLease { .. } => "stale_lease",
                JobError::NotActive(_) => "not_active",
                JobError::NotFound => "not_found",
                JobError::UnsupportedVersion(_) => "unsupported_version",
                JobError::Corrupt => "corrupt",
                JobError::Io(_) => "storage_error",
                _ => "renewal_refused",
            };
            self.failures = self.failures.saturating_add(1);
            let recorded = self.registry.record_job_renewal_failure(
                &self.checkout_id,
                &self.execution_id,
                &self.job_id,
                code,
            );
            tracing::warn!(
                operation = "validation_job_renewal",
                checkout_id = self.checkout_id.as_str(),
                execution_id = self.execution_id.as_str(),
                job_id = self.job_id.as_str(),
                error = code,
                failures = self.failures,
                recorded_failures = recorded.as_ref().ok().copied(),
                diagnostic_error = recorded.as_ref().err().map(OrchestrationError::code),
                "hosted validation Job lease renewal failed"
            );
        }
        renewed
    }
}

impl RunnerJob {
    /// Show the runner among the machine's Jobs. Best effort: a Job store that cannot
    /// be written never holds the step back.
    fn publish(
        store: hotsheet_jobs::JobStore,
        registry: &HostedValidationRegistry,
        spec: &StepSpec,
    ) -> Option<Self> {
        use hotsheet_jobs::{
            Acquire, ActiveStatus, Capabilities, ExternalRef, JobKind, NewJob, ProducerFamily,
        };
        let external = ExternalRef {
            system: RUNNER_JOB_KIND.into(),
            id: spec.execution_id.clone(),
        };
        let (job, _) = store
            .find_or_create(
                NewJob {
                    checkout_id: spec.checkout_id.clone(),
                    kind: JobKind {
                        family: ProducerFamily::Owned,
                        name: RUNNER_JOB_KIND.into(),
                    },
                    job_key: format!("{RUNNER_JOB_KIND}:{}", spec.checkout_id),
                    title: spec
                        .title
                        .clone()
                        .unwrap_or_else(|| "Validation step".into()),
                    capabilities: Capabilities::default(),
                    ticket: None,
                    external: Some(external.clone()),
                    retry_of: None,
                    url: None,
                },
                |job| job.external.as_ref() == Some(&external),
            )
            .ok()?;
        let (_, token) = store
            .acquire(
                &spec.checkout_id,
                &job.id,
                Acquire {
                    owner: format!("runner-{}", std::process::id()),
                    status: ActiveStatus::Running,
                    launch_id: spec.launch_id.clone(),
                    external: Some(external),
                },
            )
            .ok()?;
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        // The lease is renewed at a third of its length while the step runs: a local
        // file write, like the watch monitor's, never a request. Ending the step ends
        // the wait at once.
        let heartbeat = {
            let every = Duration::from_millis((store.config().lease_ms / 3).max(100));
            let mut heartbeat = RunnerJobHeartbeat {
                store: store.clone(),
                registry: registry.clone(),
                checkout_id: spec.checkout_id.clone(),
                execution_id: spec.execution_id.clone(),
                job_id: job.id.clone(),
                token: token.clone(),
                failures: 0,
            };
            std::thread::spawn(move || {
                while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                    stopped.recv_timeout(every)
                {
                    // This Job only mirrors the step, which still runs under its registry.
                    let _ = heartbeat.renew();
                }
            })
        };
        Some(Self {
            store,
            checkout_id: spec.checkout_id.clone(),
            job_id: job.id,
            token,
            stop,
            heartbeat: Some(heartbeat),
        })
    }

    /// Record how the step ended, by codes and numbers.
    fn finish(mut self, outcome: &ExecutionOutcome) {
        let _ = self.stop.send(()); // the receiver may be gone; nothing to tell
        if let Some(heartbeat) = self.heartbeat.take() {
            let _ = heartbeat.join(); // a panicked worker has nothing left to undo
        }
        let end = serde_json::to_value(outcome.end)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        let mut refs = std::collections::BTreeMap::from([
            ("end".to_owned(), end.clone()),
            ("duration_ms".to_owned(), outcome.duration_ms.to_string()),
        ]);
        if let Some(code) = outcome.exit_code {
            refs.insert("exit_code".to_owned(), code.to_string());
        }
        let result = hotsheet_jobs::Outcome {
            summary: Some(match outcome.exit_code {
                Some(code) => format!("ended {end} with exit code {code}"),
                None => format!("ended {end}"),
            }),
            refs,
        };
        let (checkout, job) = (&self.checkout_id, &self.job_id);
        let _ = match outcome.end {
            ExecutionEnd::Cancelled => {
                self.store
                    .confirm_cancel(checkout, job, &self.token, result)
            }
            ExecutionEnd::Exited if outcome.exit_code == Some(0) => self.store.finish(
                checkout,
                job,
                &self.token,
                hotsheet_jobs::FinalStatus::Succeeded,
                result,
            ),
            _ => self.store.finish(
                checkout,
                job,
                &self.token,
                hotsheet_jobs::FinalStatus::Failed,
                result,
            ),
        };
    }
}

/// HS2-G3VAK4: a detached Git worktree of one commit, made for one execution so it runs
/// exactly that commit's tracked files and never a working tree's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worktree {
    /// The repository it is made from.
    pub repository: PathBuf,
    /// Where it is made; private to this machine's home.
    pub path: PathBuf,
    /// The full commit it holds.
    pub commit: String,
}

impl Worktree {
    fn git(&self, args: &[&std::ffi::OsStr]) -> std::io::Result<()> {
        let status = hotsheet_ticketing::git::command_in(&self.repository)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other("git worktree"))
        }
    }

    /// Make it. A leftover of an earlier attempt of the same execution is replaced.
    pub fn create(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            private_dir(parent)?;
        }
        self.remove();
        self.git(&[
            "worktree".as_ref(),
            "add".as_ref(),
            "--detach".as_ref(),
            "--force".as_ref(),
            self.path.as_os_str(),
            self.commit.as_ref(),
        ])
    }

    /// Remove it, best effort, and forget its administrative record.
    pub fn remove(&self) {
        let _ = self.git(&[
            "worktree".as_ref(),
            "remove".as_ref(),
            "--force".as_ref(),
            self.path.as_os_str(),
        ]);
        let _ = fs::remove_dir_all(&self.path); // best-effort cleanup
        let _ = self.git(&["worktree".as_ref(), "prune".as_ref()]);
    }
}

/// Where a checkout's step launches live.
pub(super) fn steps_dir(home: &Path, checkout_id: &str) -> PathBuf {
    home.join(VALIDATION_STEPS_DIRECTORY).join(checkout_id)
}

fn file(home: &Path, checkout_id: &str, execution_id: &str, suffix: &str) -> PathBuf {
    steps_dir(home, checkout_id).join(format!("{execution_id}.{suffix}"))
}

#[cfg(unix)]
fn private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir_all(path)
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    std::io::Write::write_all(&mut options.open(path)?, bytes)
}

#[cfg(unix)]
fn detach(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(windows)]
fn detach(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(any(unix, windows)))]
fn detach(_command: &mut std::process::Command) {}

/// A runner this process started.
pub(super) struct Launched {
    /// The runner's identity when it could be read at once; the runner records its own
    /// as soon as it runs.
    pub identity: Option<StepProcess>,
    /// Set once the runner process has exited and been reaped by this process.
    pub exited: Arc<AtomicBool>,
}

/// Write the spec and start its runner. The runner is reaped by a thread of this
/// process, so a runner that ends never reads as alive, and `exited` says it ended.
pub(super) fn launch(home: &Path, spec: &StepSpec) -> std::io::Result<Launched> {
    let directory = steps_dir(home, &spec.checkout_id);
    private_dir(&directory)?;
    let cli = hotsheet_aitools::launch_safety::hotsheet_cli()
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::NotFound, error.to_string()))?;
    let mut command = hotsheet_ticketing::git::launch(cli);
    command
        .args([
            "orchestration",
            "step-runner",
            "--checkout",
            &spec.checkout_id,
            "--execution",
            &spec.execution_id,
        ])
        .env("HOTSHEET_HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut command);
    // HS2-8CGT4R: Windows would hand the runner this process's inheritable standard
    // handles, so a caller reading this process's output would wait for the runner too.
    // Unix keeps the posix_spawn path (HS2-H1EK8R); its stdio is already null.
    #[cfg(windows)]
    hotsheet_process_journal::close_inherited_descriptors(&mut command);
    let mut child = hotsheet_process_journal::LaunchContext {
        journal: hotsheet_process_journal::ProcessJournal::at(home),
        supervisor: "hotsheet-cli",
        purpose: hotsheet_process_journal::Purpose::ValidationStep,
        project_id: None,
        session_id: None,
        binary_revision: hotsheet_launch::build_revision().map(str::to_owned),
    }
    .spawn_identified(&mut command, |identity| {
        let mut identified = spec.clone();
        identified.launch_id = Some(identity.to_owned());
        let bytes = serde_json::to_vec(&identified).map_err(std::io::Error::other)?;
        write_private(
            &file(home, &spec.checkout_id, &spec.execution_id, "json"),
            &bytes,
        )
    })?;
    let pid = child.id();
    let exited = Arc::new(AtomicBool::new(false));
    let reaped = exited.clone();
    // HS2-H1CSSN: not a runtime task: it only reaps the runner, and ends with it.
    std::thread::spawn(move || {
        let _ = child.wait(); // best-effort reap after the kill
        reaped.store(true, Ordering::SeqCst);
    });
    Ok(Launched {
        identity: super::step_process::spawned_started(pid).map(|started| StepProcess {
            pid,
            started,
            host_pid: pid,
            host_started: started,
        }),
        exited,
    })
}

/// Ask a step's runner to stop it. Best effort; the runner records the end.
pub(super) fn request_cancel(home: &Path, checkout_id: &str, execution_id: &str) {
    let path = file(home, checkout_id, execution_id, "cancel");
    if private_dir(&steps_dir(home, checkout_id)).is_ok() {
        let _ = fs::write(path, b"");
    }
}

/// Whether a runner of another process still runs this execution.
pub(super) fn runner_alive(
    record: &hotsheet_ticketing::orchestration::HostedValidationRecord,
) -> bool {
    record.outcome.is_none()
        && record.process.is_some_and(|process| {
            process.host_pid != std::process::id()
                && process_started(process.host_pid) == Some(process.host_started)
        })
}

/// The runner: claim the spec, run the step, record its end. Runs nothing when the
/// spec was already claimed or the execution is no longer waiting to run.
pub fn run_validation_step(
    home: &Path,
    checkout_id: &str,
    execution_id: &str,
) -> Result<(), OrchestrationError> {
    // HS2-Z22J7C: the shared grammar allows dots, so require a normal component too.
    for id in [checkout_id, execution_id] {
        valid_identifier(id)?;
        if !matches!(
            Path::new(id).components().next(),
            Some(Component::Normal(_))
        ) {
            return Err(OrchestrationError::Invalid(
                "normal path component required",
            ));
        }
    }
    let spec_path = file(home, checkout_id, execution_id, "json");
    let taken = file(home, checkout_id, execution_id, "taken");
    // The claim: only one runner moves the spec.
    if fs::rename(&spec_path, &taken).is_err() {
        return Err(OrchestrationError::NotFound);
    }
    let spec: Result<StepSpec, OrchestrationError> = fs::read(&taken)
        .map_err(OrchestrationError::Storage)
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|_| OrchestrationError::Corrupt));
    let registry = HostedValidationRegistry::new(home);
    let result = spec.and_then(|spec| {
        if spec.checkout_id != checkout_id || spec.execution_id != execution_id {
            return Err(OrchestrationError::Corrupt);
        }
        if registry.known(checkout_id, execution_id)? != HostedValidationKnown::Accepted {
            return Ok(());
        }
        // Any host process can tell from now on that this runner holds the step.
        let me = std::process::id();
        if let Some(started) = process_started(me) {
            let runner = StepProcess {
                pid: me,
                started,
                host_pid: me,
                host_started: started,
            };
            record_runner_process(&registry, checkout_id, execution_id, runner);
        }
        run_claimed(home, &registry, &spec);
        Ok(())
    });
    // Removing the claim is the change a waiting host wakes on.
    let _ = fs::remove_file(file(home, checkout_id, execution_id, "cancel"));
    let _ = fs::remove_file(&taken); // best-effort cleanup
    result
}

fn record_runner_process(
    registry: &HostedValidationRegistry,
    checkout_id: &str,
    execution_id: &str,
    process: StepProcess,
) {
    if let Err(error) = registry.launched(checkout_id, execution_id, process) {
        super::record_best_effort_failure(
            "validation_registry_runner_launched",
            Some(checkout_id),
            Some(execution_id),
            error.code(),
        );
        // A detached runner has no stderr. Keep bounded evidence outside the registry.
        super::best_effort(
            "validation_registry_runner_diagnostic_write",
            Some(checkout_id),
            Some(execution_id),
            registry.record_runner_process_write_failure(checkout_id, execution_id, &error),
        );
    }
}

fn run_claimed(home: &Path, registry: &HostedValidationRegistry, spec: &StepSpec) {
    // HS2-BWAPSX: shown among the machine's Jobs while it runs.
    let job = RunnerJob::publish(hotsheet_jobs::JobStore::at(home), registry, spec);
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let marker = file(home, &spec.checkout_id, &spec.execution_id, "cancel");
    let watcher = {
        let (cancel, done, marker) = (cancel.clone(), done.clone(), marker.clone());
        let directory = steps_dir(home, &spec.checkout_id);
        std::thread::spawn(move || {
            // HS2-WD475E: the marker is checked before and between waits, and the
            // watcher starts in the background. Started first and in the way, a start
            // that took seconds on a loaded machine kept a cancel unseen that long; a
            // watcher that could not start ended this thread, so a cancel was never seen.
            let waiter = hotsheet_jobs::ChangeWaiter::starting(&[directory.as_path()]).ok();
            while !done.load(Ordering::SeqCst) {
                if marker.exists() {
                    cancel.store(true, Ordering::SeqCst);
                    return;
                }
                match &waiter {
                    Some(waiter) => {
                        waiter.wait(Duration::from_secs(1));
                    }
                    // A local file check each re-check; no request is made.
                    None => std::thread::sleep(CANCEL_RECHECK),
                }
            }
        })
    };
    let record = |pid| {
        super::step_process::record_step(
            registry.clone(),
            spec.checkout_id.clone(),
            spec.execution_id.clone(),
            pid,
        );
    };
    let outcome = if marker.exists() {
        ExecutionOutcome {
            end: ExecutionEnd::Cancelled,
            exit_code: None,
            signal: None,
            started_at_ms: spec.started_at_ms,
            duration_ms: 0,
            stdout: None,
            stderr: None,
        }
    } else {
        super::validation::execute_reporting(
            &spec.root,
            &spec.program,
            &spec.args,
            Duration::from_secs(u64::from(spec.timeout_seconds)),
            spec.output_limit,
            spec.started_at_ms,
            &cancel,
            &spec.execution_id,
            spec.retain.as_deref(),
            &record,
        )
    };
    done.store(true, Ordering::SeqCst);
    if let Some(worktree) = &spec.worktree {
        worktree.remove();
    }
    if let Some(job) = job {
        job.finish(&outcome);
    }
    finish_best_effort(
        registry,
        &spec.checkout_id,
        &spec.execution_id,
        spec.started_at_ms + outcome.duration_ms,
        outcome,
    );
    let _ = watcher.join(); // a panicked worker has nothing left to undo
}

/// Keep the caller's existing terminal and cleanup behavior, with evidence when
/// the registry could not record the outcome (HS2-NNKBEE).
pub(super) fn finish_best_effort(
    registry: &HostedValidationRegistry,
    checkout_id: &str,
    execution_id: &str,
    now_ms: u64,
    outcome: ExecutionOutcome,
) {
    if let Err(error) = registry.finish(checkout_id, execution_id, now_ms, outcome) {
        let recorded = registry.record_outcome_write_failure(checkout_id, execution_id, &error);
        tracing::warn!(
            operation = "validation_outcome_write",
            checkout_id = valid_identifier(checkout_id).is_ok().then_some(checkout_id),
            execution_id = valid_identifier(execution_id)
                .is_ok()
                .then_some(execution_id),
            error = error.code(),
            recorded_failures = recorded.as_ref().ok().copied(),
            diagnostic_error = recorded.as_ref().err().map(OrchestrationError::code),
            "hosted validation outcome could not be recorded"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};
    use std::sync::Mutex;

    use super::*;

    const DIAGNOSTIC_FILE: &str = "orchestration-validation-job-renewal-failures.json";
    const PAYLOAD: &str = "synthetic-unreportable-job-payload";

    struct WarningWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for WarningWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn capture_warnings() -> (
        Arc<Mutex<Vec<u8>>>,
        impl tracing::Subscriber + Send + Sync + 'static,
    ) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let output = lines.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || WarningWriter(output.clone()))
            .finish();
        (lines, subscriber)
    }

    #[test]
    fn hs2_nnkbee_records_outcome_failures_without_raw_fields() {
        let home = tempfile::tempdir().unwrap();
        let registry = HostedValidationRegistry::new(home.path());
        let checkout = "sample-0123456789ab";
        let execution = ulid::Ulid::from(1_u128).to_string();
        let failed_execution = ulid::Ulid::from(2_u128).to_string();
        let diagnostic = home
            .path()
            .join("orchestration-validation-outcome-write-failures.json");
        let outcome = ExecutionOutcome {
            end: ExecutionEnd::Exited,
            exit_code: Some(0),
            signal: None,
            started_at_ms: 10,
            duration_ms: 3,
            stdout: None,
            stderr: None,
        };
        let (warnings, subscriber) = capture_warnings();
        tracing::subscriber::with_default(subscriber, || {
            registry.accept(checkout, &execution, 10).unwrap();
            finish_best_effort(&registry, checkout, &execution, 13, outcome.clone());
            let later = ExecutionOutcome {
                exit_code: Some(1),
                ..outcome.clone()
            };
            finish_best_effort(&registry, checkout, &execution, 14, later);
            assert_eq!(
                registry.known(checkout, &execution).unwrap(),
                HostedValidationKnown::Finished(outcome.clone())
            );
            assert!(!diagnostic.exists());
            assert!(warnings.lock().unwrap().is_empty());

            fs::write(
                home.path().join("orchestration-hosted-validations.json"),
                PAYLOAD,
            )
            .unwrap();
            finish_best_effort(&registry, checkout, &failed_execution, 13, outcome.clone());
            let restarted = HostedValidationRegistry::new(home.path());
            finish_best_effort(&restarted, checkout, &failed_execution, 14, outcome.clone());
            finish_best_effort(
                &restarted,
                "/synthetic/private/path",
                &failed_execution,
                15,
                outcome,
            );
        });
        let evidence = fs::read_to_string(diagnostic).unwrap();
        let record: serde_json::Value = serde_json::from_str(&evidence).unwrap();
        let executions = record["executions"].as_array().unwrap();
        assert_eq!(executions.len(), 1);
        assert_eq!(executions[0]["checkout_id"], checkout);
        assert_eq!(executions[0]["execution_id"], failed_execution);
        assert_eq!(executions[0]["count"], 2);
        assert_eq!(executions[0]["last_error"], "corrupt_orchestration_data");
        let warnings = String::from_utf8(warnings.lock().unwrap().clone()).unwrap();
        assert_eq!(warnings.matches("validation_outcome_write").count(), 3);
        assert!(warnings.contains("corrupt_orchestration_data"));
        for text in [evidence, warnings] {
            assert!(!text.contains(PAYLOAD));
            assert!(!text.contains("/synthetic/private/path"));
        }
    }

    #[test]
    fn hs2_na5th8_runner_process_failures_are_counted_without_raw_fields() {
        let home = tempfile::tempdir().unwrap();
        let registry = HostedValidationRegistry::new(home.path());
        let checkout = "sample-0123456789ab";
        let execution = ulid::Ulid::from(1_u128).to_string();
        let diagnostic = home
            .path()
            .join("orchestration-validation-runner-process-write-failures.json");
        let process = StepProcess {
            pid: 123,
            started: 456,
            host_pid: 123,
            host_started: 456,
        };
        let (warnings, subscriber) = capture_warnings();
        tracing::subscriber::with_default(subscriber, || {
            registry.accept(checkout, &execution, 10).unwrap();
            record_runner_process(&registry, checkout, &execution, process);
            let accepted = registry.record(checkout, &execution).unwrap().unwrap();
            assert_eq!(accepted.process, Some(process));
            assert!(!diagnostic.exists());
            assert!(warnings.lock().unwrap().is_empty());

            fs::write(
                home.path().join("orchestration-hosted-validations.json"),
                PAYLOAD,
            )
            .unwrap();
            record_runner_process(&registry, checkout, &execution, process);
            record_runner_process(
                &HostedValidationRegistry::new(home.path()),
                checkout,
                &execution,
                process,
            );
            record_runner_process(&registry, "/synthetic/private/path", &execution, process);
        });

        let evidence = fs::read_to_string(diagnostic).unwrap();
        let record: serde_json::Value = serde_json::from_str(&evidence).unwrap();
        let executions = record["executions"].as_array().unwrap();
        assert_eq!(executions.len(), 1);
        assert_eq!(executions[0]["checkout_id"], checkout);
        assert_eq!(executions[0]["execution_id"], execution);
        assert_eq!(executions[0]["count"], 2);
        assert_eq!(executions[0]["last_error"], "corrupt_orchestration_data");

        let warnings = String::from_utf8(warnings.lock().unwrap().clone()).unwrap();
        assert_eq!(
            warnings
                .matches("validation_registry_runner_launched")
                .count(),
            3
        );
        assert!(warnings.contains("operation=\"validation_registry_runner_launched\""));
        assert!(warnings.contains("corrupt_orchestration_data"));
        assert!(warnings.contains("failure_count="));
        assert!(warnings.contains(&execution));
        for text in [evidence, warnings] {
            assert!(!text.contains(PAYLOAD));
            assert!(!text.contains("/synthetic/private/path"));
        }
    }

    #[test]
    fn hs2_x6q8zj_legacy_specs_keep_lease_only_recovery() {
        let legacy = serde_json::json!({
            "checkout_id": "sample-0123456789ab", "execution_id": "synthetic-execution",
            "root": ".", "program": "synthetic-program", "args": [],
            "timeout_seconds": 1, "started_at_ms": 0, "output_limit": 0
        });
        let mut spec: StepSpec = serde_json::from_value(legacy).unwrap();
        assert_eq!(spec.launch_id, None);
        assert!(
            serde_json::to_value(&spec)
                .unwrap()
                .get("launch_id")
                .is_none()
        );
        spec.launch_id = Some(ulid::Ulid::new().to_string());
        let restored: StepSpec =
            serde_json::from_slice(&serde_json::to_vec(&spec).unwrap()).unwrap();
        assert_eq!(restored, spec);
    }

    fn runner_job(home: &Path) -> (RunnerJob, RunnerJobHeartbeat) {
        let registry = HostedValidationRegistry::new(home);
        let spec = StepSpec {
            checkout_id: "sample-0123456789ab".into(),
            execution_id: ulid::Ulid::from(1_u128).to_string(),
            root: home.into(),
            program: "synthetic-program".into(),
            args: vec![PAYLOAD.into()],
            timeout_seconds: 1,
            started_at_ms: 0,
            output_limit: 0,
            retain: None,
            worktree: None,
            title: None,
            launch_id: None,
        };
        let store = hotsheet_jobs::JobStore::with(
            home,
            Arc::new(hotsheet_jobs::SystemClock),
            Arc::new(hotsheet_jobs::UlidSource),
            hotsheet_jobs::StoreConfig {
                // This fixture drives renewals directly, without waiting on the runner clock.
                lease_ms: 3_600_000,
                ..Default::default()
            },
        );
        let runner = RunnerJob::publish(store.clone(), &registry, &spec).unwrap();
        let heartbeat = RunnerJobHeartbeat {
            store,
            registry,
            checkout_id: spec.checkout_id,
            execution_id: spec.execution_id,
            job_id: runner.job_id.clone(),
            token: runner.token.clone(),
            failures: 0,
        };
        (runner, heartbeat)
    }

    fn successful_outcome() -> ExecutionOutcome {
        ExecutionOutcome {
            end: ExecutionEnd::Exited,
            exit_code: Some(0),
            signal: None,
            started_at_ms: 0,
            duration_ms: 1,
            stdout: None,
            stderr: None,
        }
    }

    #[test]
    fn hs2_bd3w2v_renewal_warnings_and_durable_count_contain_only_ids_and_codes() {
        use hotsheet_jobs::JobError;

        let home = tempfile::tempdir().unwrap();
        let summary = home.path().join(DIAGNOSTIC_FILE);
        let (runner, mut heartbeat) = runner_job(home.path());
        let renewed = heartbeat.renew().unwrap();
        assert!(!summary.exists());

        let (lines, subscriber) = capture_warnings();
        tracing::subscriber::with_default(subscriber, || {
            heartbeat.token.generation += 1;
            assert!(matches!(
                heartbeat.renew(),
                Err(JobError::StaleLease { .. })
            ));
            assert_eq!(
                heartbeat
                    .store
                    .get(&heartbeat.checkout_id, &heartbeat.job_id)
                    .unwrap(),
                renewed,
            );
            heartbeat.token = runner.token.clone();
            let record = heartbeat
                .store
                .checkout_dir(&heartbeat.checkout_id)
                .unwrap()
                .join(&heartbeat.job_id)
                .join("job.json");
            let previous = fs::read(&record).unwrap();
            fs::write(&record, PAYLOAD).unwrap();
            assert!(matches!(heartbeat.renew(), Err(JobError::Corrupt)));
            fs::write(&record, previous).unwrap();
            assert!(heartbeat.renew().is_ok());
        });
        let log = String::from_utf8(lines.lock().unwrap().clone()).unwrap();
        for field in [
            "validation_job_renewal",
            "stale_lease",
            "corrupt",
            "failures=2",
            &heartbeat.checkout_id,
            &heartbeat.execution_id,
            &heartbeat.job_id,
        ] {
            assert!(log.contains(field));
        }
        assert!(!log.contains(PAYLOAD));
        assert!(!log.contains(home.path().to_str().unwrap()));

        let bytes = fs::read(&summary).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            serde_json::json!({
                "schema_version": 1,
                "count": 2,
                "checkout_id": heartbeat.checkout_id,
                "execution_id": heartbeat.execution_id,
                "job_id": heartbeat.job_id,
                "last_error": "corrupt",
            }),
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(summary).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        runner.finish(&successful_outcome());
    }

    fn finish_despite_unavailable_observation(home: &Path, diagnostic_code: &str) {
        use hotsheet_jobs::{JobError, Status};

        let (runner, mut heartbeat) = runner_job(home);
        heartbeat.token.generation += 1;
        let (send, receive) = std::sync::mpsc::channel();
        let (lines, subscriber) = capture_warnings();
        let handle = std::thread::spawn(move || {
            let renewed = tracing::subscriber::with_default(subscriber, || heartbeat.renew());
            runner.finish(&successful_outcome());
            let finished = heartbeat
                .store
                .get(&heartbeat.checkout_id, &heartbeat.job_id)
                .unwrap();
            send.send((renewed, finished.status)).unwrap();
        });
        let (renewed, status) = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(renewed, Err(JobError::StaleLease { .. })));
        assert_eq!(status, Status::Succeeded);
        handle.join().unwrap();
        let log = String::from_utf8(lines.lock().unwrap().clone()).unwrap();
        assert!(log.contains(&format!("diagnostic_error=\"{diagnostic_code}\"")));
        assert!(!log.contains(home.to_str().unwrap()));
    }

    #[test]
    fn hs2_bd3w2v_unavailable_observation_does_not_wait_or_change_job_completion() {
        let busy = tempfile::tempdir().unwrap();
        let summary = busy.path().join(DIAGNOSTIC_FILE);
        let lock = fs::File::create(summary.with_extension("json.lock")).unwrap();
        let held = hotsheet_ticketing::FileLock::acquire(lock).unwrap();
        finish_despite_unavailable_observation(busy.path(), "conflict");
        assert!(!summary.exists());
        drop(held);

        let unavailable = tempfile::tempdir().unwrap();
        let directory = unavailable.path().join(DIAGNOSTIC_FILE);
        fs::create_dir(&directory).unwrap();
        finish_despite_unavailable_observation(unavailable.path(), "invalid_request");
        assert!(directory.is_dir());
    }

    #[test]
    fn hs2_z22j7c_runner_validates_ids_before_opening_step_storage() {
        let home = tempfile::tempdir().unwrap();
        let checkout = "sample-0123456789ab";
        let execution = ulid::Ulid::from(1_u128).to_string();
        let overlong = "a".repeat(161);

        for malformed in ["", "two words", overlong.as_str()] {
            assert!(matches!(
                run_validation_step(home.path(), malformed, &execution),
                Err(OrchestrationError::Invalid(_))
            ));
            assert!(matches!(
                run_validation_step(home.path(), checkout, malformed),
                Err(OrchestrationError::Invalid(_))
            ));
        }
        assert!(matches!(
            run_validation_step(home.path(), checkout, &execution),
            Err(OrchestrationError::NotFound)
        ));
        assert!(home.path().read_dir().unwrap().next().is_none());
    }
}
