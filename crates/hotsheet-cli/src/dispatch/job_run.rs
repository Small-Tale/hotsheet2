//! Owned commands and bounded output capture (HS2-V4Q2MA).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::Args;
use hotsheet_jobs::{
    Acquire, ActiveStatus, ChangeWaiter, FeedLine, FeedStream, FinalStatus, JobStore, Outcome,
    ProducerFamily,
};
use hotsheet_process_journal::{ExitReason, LaunchMeta, ProcessJournal, Purpose};

use super::claim_process::GuardedChild;

#[derive(Args)]
pub(crate) struct RunArgs {
    #[arg(long)]
    title: String,
    #[arg(long)]
    job_key: Option<String>,
    /// Parse a declared test-runner protocol while retaining owned-process cancellation.
    #[arg(long, value_parser = ["check", "nextest", "vitest", "playwright"])]
    kind: Option<String>,
    #[arg(long, default_value = ".")]
    checkout: String,
    #[arg(long)]
    ticket: Option<String>,
    /// Retain private argv and cwd so an explicit job retry can replay this command.
    #[arg(long)]
    retryable: bool,
    #[arg(last = true, required = true, num_args = 1..)]
    command: Vec<OsString>,
}

enum OutputEvent {
    Line(FeedLine),
    Failed,
    End,
}

/// A bounded channel and capped line buffer prevent a noisy child growing CLI memory.
fn capture(
    mut input: impl Read + Send + 'static,
    stream: FeedStream,
    sender: SyncSender<OutputEvent>,
) {
    std::thread::spawn(move || {
        let mut bytes = [0; 1024];
        let mut line = Vec::with_capacity(hotsheet_jobs::MAX_FEED_LINE_BYTES);
        loop {
            match input.read(&mut bytes) {
                Ok(0) => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    let _ = sender.send(OutputEvent::Failed); // The receiver may have closed.
                    break;
                }
                Ok(count) => {
                    for byte in &bytes[..count] {
                        if *byte == b'\n' {
                            if sender
                                .send(OutputEvent::Line(FeedLine {
                                    stream,
                                    text: String::from_utf8_lossy(&line).into_owned(),
                                }))
                                .is_err()
                            {
                                return;
                            }
                            line.clear();
                        } else if line.len() < hotsheet_jobs::MAX_FEED_LINE_BYTES {
                            line.push(*byte);
                        }
                    }
                }
            }
        }
        if !line.is_empty() {
            let _ = sender.send(OutputEvent::Line(FeedLine {
                stream,
                text: String::from_utf8_lossy(&line).into_owned(),
            })); // A closed receiver cannot collect the final line.
        }
        let _ = sender.send(OutputEvent::End); // the receiver may be gone; nothing to tell
    });
}

fn output(child: &mut GuardedChild) -> Receiver<OutputEvent> {
    let (sender, receiver) = mpsc::sync_channel(64);
    let (stdout, stderr) = child.take_output();
    if let Some(stdout) = stdout {
        capture(stdout, FeedStream::Out, sender.clone());
    }
    if let Some(stderr) = stderr {
        capture(stderr, FeedStream::Err, sender.clone());
    }
    receiver
}

fn take_lines(
    receiver: &Receiver<OutputEvent>,
    ended: &mut usize,
    failed: &mut bool,
) -> Vec<FeedLine> {
    let mut lines = Vec::new();
    for _ in 0..hotsheet_jobs::MAX_FEED_BATCH {
        match receiver.try_recv() {
            Ok(OutputEvent::Line(line)) => lines.push(line),
            Ok(OutputEvent::End) => *ended += 1,
            Ok(OutputEvent::Failed) => *failed = true,
            Err(_) => break,
        }
    }
    lines
}

pub(super) fn run(home: &Path, args: RunArgs) -> Result<()> {
    let checkout = super::jobs::resolve_checkout_id(home, &args.checkout)?;
    let store = JobStore::at(home);
    let kind = args
        .kind
        .as_deref()
        .map(super::job_kind::manifest)
        .transpose()?;
    let key = args.job_key.unwrap_or_else(|| {
        kind.as_ref()
            .map_or_else(|| "command".into(), |kind| kind.key(&args.command))
    });
    let recipe = super::job_retry::CommandRecipe::new(
        args.command,
        std::env::current_dir()?,
        args.retryable,
    )?;
    let mut new = super::job_report::new_job(
        checkout.clone(),
        args.title,
        key,
        super::job_report::ticket_link(args.ticket.as_deref())?,
        ProducerFamily::Owned,
        true,
    );
    if let Some(kind) = kind {
        new.kind.name = kind.id;
        new.capabilities = kind.capabilities;
    }
    new.capabilities.retry = args.retryable;
    let job = store.create(new)?;
    execute(home, &store, job, recipe, args.retryable)
}

pub(super) fn execute(
    home: &Path,
    store: &JobStore,
    job: hotsheet_jobs::Job,
    recipe: super::job_retry::CommandRecipe,
    retryable: bool,
) -> Result<()> {
    let checkout = job.checkout_id.clone();
    let mut progress = if job.kind.name == "command" {
        None
    } else {
        Some(super::job_kind::Progress::new(&super::job_kind::manifest(
            &job.kind.name,
        )?))
    };
    // HS2-TF6AZT: even a queued cancellation must retain its opted-in recipe.
    // A registration failure still becomes a failed outcome after acquiring ownership.
    let registered = if retryable {
        recipe.save(store, &checkout, &job.id)
    } else {
        Ok(())
    };
    let (job, token) = store.acquire(
        &checkout,
        &job.id,
        Acquire {
            owner: format!("command-{}", job.id),
            status: ActiveStatus::Running,
            launch_id: None,
            external: None,
        },
    )?;
    if store.get(&checkout, &job.id)?.cancel_requested_ms.is_some() {
        let cancelled = store.confirm_cancel(&checkout, &job.id, &token, Outcome::default())?;
        emit(&cancelled, store)?;
        bail!("Job was cancelled before its command started");
    }
    let spawned =
        registered.and_then(|()| GuardedChild::spawn_in(&recipe.command, true, Some(&recipe.cwd)));
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            let job = store.finish(
                &checkout,
                &job.id,
                &token,
                FinalStatus::Failed,
                Outcome {
                    summary: Some("Command could not start".into()),
                    refs: BTreeMap::new(),
                },
            )?;
            emit(&job, store)?;
            return Err(error);
        }
    };
    let journal = ProcessJournal::at(home);
    let record = journal.start(LaunchMeta {
        pid: child.id(),
        supervisor_pid: std::process::id(),
        supervisor: "hotsheet-cli".into(),
        purpose: Purpose::CliExternal,
        project_id: Some(checkout.clone()),
        session_id: None,
        binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
    });
    let launch_id = match record {
        Ok(record) => Some(record.launch_id),
        Err(error) => {
            eprintln!(
                "Job launch journal unavailable: {}",
                hotsheet_process_journal::start_error_summary(&error)
            );
            None
        }
    };
    let job = if let Some(id) = &launch_id {
        store.attach_launch(&checkout, &job.id, &token, id)?
    } else {
        job
    };
    emit(&job, store)?;
    let receiver = output(&mut child);
    let directory = store.checkout_dir(&checkout)?;
    let waiter = ChangeWaiter::starting(&[&directory])?;
    let mut renewed = Instant::now();
    let mut ended = 0;
    let mut capture_failed = false;
    let mut stopped_at = None;
    let mut status = None;
    let mut cancelled = false;
    loop {
        let mut feed = take_lines(&receiver, &mut ended, &mut capture_failed);
        if let Some(progress) = &mut progress {
            feed.retain(|line| !progress.line(&line.text));
        }
        let progress_update = progress
            .as_mut()
            .and_then(super::job_kind::Progress::update);
        if !feed.is_empty()
            || progress_update.is_some()
            || renewed.elapsed() >= Duration::from_secs(20)
        {
            let mut update = progress_update.unwrap_or_default();
            update.feed = feed;
            store.update(&checkout, &job.id, &token, update)?;
            renewed = Instant::now();
        }
        if stopped_at.is_none() {
            if store.get(&checkout, &job.id)?.cancel_requested_ms.is_some() {
                child.stop()?;
                cancelled = true;
                stopped_at = Some(Instant::now());
            } else if let Some(exit) = child.try_wait()? {
                status = Some(exit);
                // Descendants must not hold output pipes after the leader exits.
                child.stop()?;
                stopped_at = Some(Instant::now());
            }
        }
        if let Some(stopped) = stopped_at
            && (ended == 2 || stopped.elapsed() >= Duration::from_secs(2))
        {
            break;
        }
        waiter.wait(Duration::from_millis(50));
    }
    if let Some(id) = &launch_id {
        let _ = journal.finish(
            id,
            if cancelled {
                ExitReason::Killed
            } else if status.is_some_and(|s| s.success()) {
                ExitReason::Completed
            } else {
                ExitReason::Failed
            },
        );
    }
    let mut refs = BTreeMap::new();
    if let Some(code) = status.and_then(|status| status.code()) {
        refs.insert("exit_code".into(), code.to_string());
    }
    if ended < 2 || capture_failed {
        refs.insert("feed_incomplete".into(), "true".into());
    }
    let outcome = Outcome {
        summary: None,
        refs,
    };
    let success = status.is_some_and(|status| status.success());
    if let Some(progress) = &mut progress {
        progress.finish(success, cancelled);
        if let Some(update) = progress.update() {
            store.update(&checkout, &job.id, &token, update)?;
        }
    }
    let finished = if cancelled {
        store.confirm_cancel(&checkout, &job.id, &token, outcome)?
    } else {
        store.finish(
            &checkout,
            &job.id,
            &token,
            if success {
                FinalStatus::Succeeded
            } else {
                FinalStatus::Failed
            },
            outcome,
        )?
    };
    emit(&finished, store)?;
    if cancelled {
        bail!("Job was cancelled");
    }
    if !success {
        bail!("Job command failed");
    }
    Ok(())
}

fn emit(job: &hotsheet_jobs::Job, store: &JobStore) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string(&super::jobs::job_view(job, store.now_ms())?)?
    );
    std::io::stdout().flush()?;
    Ok(())
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    #[test]
    fn hs2_tf6azt_cancelled_before_launch_keeps_the_opted_in_recipe() {
        let home = tempfile::tempdir().unwrap();
        let checkout = tempfile::tempdir().unwrap();
        let id = hotsheet_ticketing::checkouts::checkout_id(checkout.path()).unwrap();
        let store = JobStore::at(home.path());
        let mut new = super::super::job_report::new_job(
            id.clone(),
            "Synthetic cancelled launch".into(),
            "synthetic".into(),
            None,
            ProducerFamily::Owned,
            true,
        );
        new.capabilities.retry = true;
        let job = store.create(new).unwrap();
        store.request_cancel(&id, &job.id).unwrap();
        let recipe = super::super::job_retry::CommandRecipe::new(
            vec!["missing-synthetic-retry-program".into()],
            checkout.path().into(),
            true,
        )
        .unwrap();
        assert!(execute(home.path(), &store, job.clone(), recipe, true).is_err());
        assert_eq!(
            store.get(&id, &job.id).unwrap().status,
            hotsheet_jobs::Status::Cancelled
        );
        assert!(
            store
                .checkout_dir(&id)
                .unwrap()
                .join(&job.id)
                .join("command-retry.json")
                .is_file()
        );
        // Retry reaches the new producer and records its launch failure, rather than
        // refusing because the original queued cancellation lost its recipe.
        assert!(
            super::super::job_retry::retry(
                home.path(),
                super::super::job_report::JobRef {
                    id: job.id.clone(),
                    checkout: checkout.path().to_string_lossy().into_owned(),
                }
            )
            .is_err()
        );
        let jobs = store.list(&id).unwrap().jobs;
        let next = jobs
            .iter()
            .find(|next| next.retry_of.as_deref() == Some(&job.id))
            .unwrap();
        assert_eq!(next.status, hotsheet_jobs::Status::Failed);
    }
}
