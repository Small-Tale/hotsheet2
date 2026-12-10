//! Private reported-producer cancellation shared by CLI and server (HS2-WPFWS8).
use crate::job_process::GuardedChild;
use anyhow::{Context, Result, bail};
use hotsheet_jobs::{Job, JobStore, Outcome};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportedControl {
    version: u32,
    pid: Option<u32>,
    hook: Option<Vec<String>>,
    cwd: PathBuf,
    timeout_seconds: u64,
    attempted_request_ms: Option<u64>,
}

impl ReportedControl {
    /// Private registration, never included in a public Job snapshot.
    pub fn new(
        pid: Option<u32>,
        hook: Option<Vec<String>>,
        cwd: PathBuf,
        timeout_seconds: u64,
    ) -> Result<Self> {
        if pid == Some(0) || !(1..=300).contains(&timeout_seconds) || !cwd.is_absolute() {
            bail!("invalid producer control registration");
        }
        if hook.as_ref().is_some_and(|argv| {
            argv.is_empty()
                || argv[0].is_empty()
                || argv.len() > 128
                || argv.iter().map(String::len).sum::<usize>() > 32_768
        }) {
            bail!("cancel hook must have a program and bounded arguments");
        }
        Ok(Self {
            version: 1,
            pid,
            hook,
            cwd,
            timeout_seconds,
            attempted_request_ms: None,
        })
    }

    pub fn can_cancel(&self) -> bool {
        self.hook.is_some()
    }

    pub fn register(&self, store: &JobStore, checkout: &str, id: &str) -> Result<()> {
        save_control(&control_path(store, checkout, id)?, self)
    }
}

fn control_path(store: &JobStore, checkout: &str, id: &str) -> Result<PathBuf> {
    // Validate the id through the store before joining it to a path.
    store.get(checkout, id)?;
    Ok(store
        .checkout_dir(checkout)?
        .join(id)
        .join("producer-control.json"))
}

fn save_control(path: &Path, control: &ReportedControl) -> Result<()> {
    let mut temp =
        crate::job_files::private_job_temp(path.parent().context("control directory missing")?)?;
    serde_json::to_writer(&mut temp, control)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    hotsheet_sync::files::persist(temp, path)?;
    #[cfg(unix)]
    File::open(path.parent().context("control directory missing")?)?.sync_all()?;
    Ok(())
}

/// The fixed failure summary of a producer cancel hook that failed or timed out.
pub const CANCEL_FAILED_SUMMARY: &str = "Producer cancellation failed or could not be confirmed";

/// HS2-R31A38 (docs/33 §33.7): the user-facing Stop Watching request that the CLI, REST and
/// serverless MCP surfaces share. A watch Job's external operation is left alone. A Job that
/// already ended by stopping watching answers as it is, so a repeated request succeeds, as a
/// repeated cancel does. An active Job keeps the request until its monitor confirms it, so a
/// caller ensures the monitor afterwards.
pub fn request_stop_watching(
    store: &JobStore,
    checkout: &str,
    id: &str,
) -> std::result::Result<Job, hotsheet_jobs::JobError> {
    let job = store.get(checkout, id)?;
    if job.status == hotsheet_jobs::Status::Cancelled && job.stop_watching_requested_ms.is_some() {
        return Ok(job);
    }
    store.stop_watching(checkout, id)
}

pub fn cancel_reported(store: &JobStore, checkout: &str, id: &str) -> Result<Job> {
    if store.get(checkout, id)?.kind.family != hotsheet_jobs::ProducerFamily::Reported {
        bail!("cancellation control is only available for reported Jobs");
    }
    let path = control_path(store, checkout, id)?;
    let lock_path = path.with_extension("lock");
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    let Some(_guard) = hotsheet_ticketing::FileLock::try_acquire(File::open(lock_path)?)? else {
        return Ok(store.get(checkout, id)?);
    };
    let job = store.get(checkout, id)?;
    if !job.status.is_active() || job.cancel_requested_ms.is_none() {
        return Ok(job);
    }
    let token = job.token().context("reported Job has no producer token")?;
    let result = (|| -> Result<()> {
        let mut bytes = Vec::new();
        File::open(&path)?.take(65_537).read_to_end(&mut bytes)?;
        if bytes.len() > 65_536 {
            bail!("producer control exceeds limit");
        }
        let mut control: ReportedControl = serde_json::from_slice(&bytes)?;
        if control.version != 1 {
            bail!("unsupported producer control version");
        }
        if control.attempted_request_ms == job.cancel_requested_ms {
            bail!("prior cancellation attempt has no confirmed result");
        }
        let hook = control
            .hook
            .as_ref()
            .context("reported Job has no cancel hook")?
            .clone();
        control.attempted_request_ms = job.cancel_requested_ms;
        save_control(&path, &control)?;
        run_hook(
            &hook,
            &control.cwd,
            Duration::from_secs(control.timeout_seconds.clamp(1, 300)),
        )
    })();
    // A producer may have finished while its cancellation hook ran.
    let current = store.get(checkout, id)?;
    if !current.status.is_active() {
        return Ok(current);
    }
    if result.is_ok() {
        Ok(store.confirm_cancel(
            checkout,
            id,
            &token,
            Outcome {
                summary: Some("Cancellation confirmed by producer hook".into()),
                refs: BTreeMap::new(),
            },
        )?)
    } else {
        // Hook errors may contain command arguments or local output. Keep only a fixed summary.
        // The server records it for the producer without renewing the producer's lease, so a
        // dead producer's Job keeps reading Stalled and still becomes lost (HS2-FTC4FX).
        Ok(store.record_cancel_failure(checkout, id, &token, CANCEL_FAILED_SUMMARY)?)
    }
}

fn run_hook(command: &[String], cwd: &Path, timeout: Duration) -> Result<()> {
    let command: Vec<OsString> = command.iter().map(OsString::from).collect();
    let mut child = GuardedChild::spawn_quiet(&command, cwd)?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().context("reading cancellation exit")? {
            child.stop()?;
            if !status.success() {
                bail!("cancellation command failed");
            }
            return Ok(());
        }
        if started.elapsed() >= timeout {
            child.stop()?;
            bail!("cancellation command timed out");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
