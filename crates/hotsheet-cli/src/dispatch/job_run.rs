//! Owned commands and bounded output capture (HS2-V4Q2MA).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Args;
use hotsheet_jobs::{
    Acquire, ActiveStatus, ChangeWaiter, FeedLine, FeedStream, FinalStatus, JobStore, JobUpdate,
    Outcome, ProducerFamily,
};
use hotsheet_process_journal::{ExitReason, LaunchMeta, ProcessJournal, Purpose};

use super::claim_process::GuardedChild;

#[derive(Args)]
pub(crate) struct RunArgs {
    #[arg(long)]
    title: String,
    #[arg(long, default_value = "command")]
    job_key: String,
    #[arg(long, default_value = ".")]
    checkout: String,
    #[arg(long)]
    ticket: Option<String>,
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
                    let _ = sender.send(OutputEvent::Failed);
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
            }));
        }
        let _ = sender.send(OutputEvent::End);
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
    let job = store.create(super::job_report::new_job(
        checkout.clone(),
        args.title,
        args.job_key,
        super::job_report::ticket_link(args.ticket.as_deref())?,
        ProducerFamily::Owned,
        true,
    ))?;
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
        emit(&cancelled, &store)?;
        bail!("Job was cancelled before its command started");
    }
    let spawned = GuardedChild::spawn_with_output(&args.command, true);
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
            emit(&job, &store)?;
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
    emit(&job, &store)?;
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
        let feed = take_lines(&receiver, &mut ended, &mut capture_failed);
        if !feed.is_empty() || renewed.elapsed() >= Duration::from_secs(20) {
            store.update(
                &checkout,
                &job.id,
                &token,
                JobUpdate {
                    feed,
                    ..JobUpdate::default()
                },
            )?;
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
        if let Some(stopped) = stopped_at {
            if ended == 2 || stopped.elapsed() >= Duration::from_secs(2) {
                break;
            }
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
    emit(&finished, &store)?;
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

pub(super) fn run_hook(command: &[String], cwd: &Path, timeout: Duration) -> Result<()> {
    let command: Vec<OsString> = command.iter().map(OsString::from).collect();
    let mut child = GuardedChild::spawn_in(&command, true, Some(cwd))?;
    let receiver = output(&mut child);
    let started = Instant::now();
    let mut ended = 0;
    let mut capture_failed = false;
    loop {
        // Discard hook output; it is not a Job feed or a ticket result.
        take_lines(&receiver, &mut ended, &mut capture_failed);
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
