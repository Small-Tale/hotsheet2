//! Shared owned-process Job producer for CLI and configured server commands (HS2-YT619Z).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use hotsheet_jobs::{
    Acquire, ActiveStatus, ChangeWaiter, FeedLine, FeedStream, FinalStatus, Job, JobError,
    JobStore, JobUpdate, Outcome, Status,
};
use hotsheet_process_journal::{ExitReason, LaunchContext, LaunchMeta};

use crate::job_process::GuardedChild;

/// The optional progress protocol adapter. Ordinary configured commands retain every line
/// in the feed and never interpret their output as a control message.
pub trait OwnedProgress {
    fn line(&mut self, line: &str) -> bool;
    fn update(&mut self) -> Option<JobUpdate>;
    fn finish(&mut self, success: bool, cancelled: bool);
}

/// The reviewed command and its existing process-journal provenance.
pub struct OwnedJobLaunch<'a> {
    pub command: &'a [OsString],
    pub cwd: &'a Path,
    pub journal: &'a LaunchContext,
    /// A hosting server can stop its own active producers during graceful shutdown.
    pub stopping: Option<&'a AtomicBool>,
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

fn lock_interrupted(error: &JobError) -> bool {
    matches!(error, JobError::Io(error) if error.kind() == io::ErrorKind::Interrupted)
}

fn finish_launch(context: &LaunchContext, id: &str, reason: ExitReason) -> bool {
    match context.journal.finish(id, reason) {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!(launch_id = id, error_kind = ?error.kind(), "Job launch journal finish unavailable");
            false
        }
    }
}

/// Take the lease, run the exact argv under an owned process tree, and settle the Job.
/// `registered` carries any caller-specific preparation failure (such as saving a CLI
/// retry recipe); even that failure receives a durable Job outcome. The observer sees
/// the same running and terminal snapshots that the CLI has always emitted.
pub fn execute(
    store: &JobStore,
    job: Job,
    launch: OwnedJobLaunch<'_>,
    registered: Result<()>,
    mut progress: Option<&mut dyn OwnedProgress>,
    mut emit: impl FnMut(&Job) -> Result<()>,
) -> Result<()> {
    let checkout = job.checkout_id.clone();
    let stopping = || {
        launch
            .stopping
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    };
    let acquired = store.acquire(
        &checkout,
        &job.id,
        Acquire {
            owner: format!("command-{}", job.id),
            status: ActiveStatus::Running,
            launch_id: None,
            external: None,
        },
    );
    let (job, token) = match acquired {
        Ok(acquired) => acquired,
        Err(error) => {
            // A queued cancellation is already terminal, including one that wins
            // between create and acquire. It must not launch a child.
            let current = store.get(&checkout, &job.id)?;
            if current.status == Status::Cancelled {
                emit(&current)?;
                bail!("Job was cancelled before its command started");
            }
            return Err(error.into());
        }
    };
    if stopping() || store.get(&checkout, &job.id)?.cancel_requested_ms.is_some() {
        let cancelled = store.confirm_cancel(&checkout, &job.id, &token, Outcome::default())?;
        emit(&cancelled)?;
        bail!("Job was cancelled before its command started");
    }
    let spawned =
        registered.and_then(|()| GuardedChild::spawn_in(launch.command, true, Some(launch.cwd)));
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            let failed = store.finish(
                &checkout,
                &job.id,
                &token,
                FinalStatus::Failed,
                Outcome {
                    summary: Some("Command could not start".into()),
                    refs: BTreeMap::new(),
                },
            )?;
            emit(&failed)?;
            return Err(error);
        }
    };
    let context = launch.journal;
    let record = context.journal.start(LaunchMeta {
        pid: child.id(),
        supervisor_pid: std::process::id(),
        supervisor: context.supervisor.into(),
        purpose: context.purpose,
        project_id: context.project_id.clone(),
        session_id: context.session_id.clone(),
        binary_revision: context.binary_revision.clone(),
    });
    let launch_id = match record {
        Ok(record) => Some(record.launch_id),
        Err(error) => {
            tracing::warn!(
                job_id = %job.id,
                reason = %hotsheet_process_journal::start_error_summary(&error),
                "Job launch journal unavailable"
            );
            None
        }
    };
    // If a write/observer fails after spawn, stop the owned tree before settling the
    // launch identity. The lease then becomes lost through ordinary reconciliation.
    let mut exit_reason = ExitReason::Interrupted;
    let mut journal_settled = false;
    let result = (|| -> Result<()> {
        let attached = launch_id
            .as_ref()
            .map(|id| {
                store.attach_launch_with_stop(&checkout, &job.id, &token, id, launch.stopping)
            })
            .transpose();
        if stopping() && (attached.is_ok() || attached.as_ref().is_err_and(lock_interrupted)) {
            // HS2-YT619Z: attachment may be waiting for another checkout writer.
            // Stop the actual child and settle the journal before any blocking
            // durable cancellation. The launch identity can then attach safely.
            child.stop()?;
            exit_reason = ExitReason::Killed;
            if let Some(id) = &launch_id {
                journal_settled = finish_launch(context, id, exit_reason);
                if attached.is_err() {
                    store.attach_launch(&checkout, &job.id, &token, id)?;
                }
            }
            let finished = store.confirm_cancel(
                &checkout,
                &job.id,
                &token,
                Outcome {
                    summary: None,
                    refs: BTreeMap::from([("feed_incomplete".into(), "true".into())]),
                },
            )?;
            emit(&finished)?;
            bail!("Job was cancelled");
        }
        let job = attached?.unwrap_or(job);
        emit(&job)?;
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
            let progress_update = progress.as_mut().and_then(|progress| progress.update());
            if !feed.is_empty()
                || progress_update.is_some()
                || renewed.elapsed() >= Duration::from_secs(20)
            {
                let mut update = progress_update.unwrap_or_default();
                update.feed = feed;
                // A live child must not outlast host shutdown while another process
                // holds the checkout lock. Once the tree is stopped, normal durable
                // settlement can wait without leaving a running process behind.
                let stop = if stopped_at.is_none() {
                    launch.stopping
                } else {
                    None
                };
                match store.update_with_stop(&checkout, &job.id, &token, update, stop) {
                    Ok(_) => renewed = Instant::now(),
                    Err(error) if stopping() && lock_interrupted(&error) => {
                        child.stop()?;
                        cancelled = true;
                        capture_failed = true;
                        break;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            if stopped_at.is_none() {
                if stopping() || store.get(&checkout, &job.id)?.cancel_requested_ms.is_some() {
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
        exit_reason = if cancelled {
            ExitReason::Killed
        } else if success {
            ExitReason::Completed
        } else {
            ExitReason::Failed
        };
        // Preserve the CLI contract: a normal terminal snapshot is published
        // after the exact launch journal has been settled. A live lease covers
        // the bounded drain and this write before the final Job outcome.
        if let Some(id) = &launch_id {
            journal_settled = finish_launch(context, id, exit_reason);
        }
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
        emit(&finished)?;
        if cancelled {
            bail!("Job was cancelled");
        }
        if !success {
            bail!("Job command failed");
        }
        Ok(())
    })();
    // The usual exit/cancel path stopped the tree; stop is idempotent on that path.
    // Retain the original error if both the producer operation and cleanup fail.
    let stopped = child.stop();
    if stopped.is_ok()
        && !journal_settled
        && let Some(id) = &launch_id
    {
        finish_launch(context, id, exit_reason); // The helper logs a failed best-effort retry.
    }
    result?;
    stopped?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_jobs::{Capabilities, JobKind, NewJob, ProducerFamily};
    use hotsheet_process_journal::{ProcessJournal, Purpose};

    #[test]
    fn hs2_yt619z_cancelled_queued_job_and_stopping_host_never_launch() {
        let home = tempfile::tempdir().unwrap();
        let store = JobStore::at(home.path());
        let checkout = "synthetic-0123456789ab";
        let journal = LaunchContext {
            journal: ProcessJournal::at(home.path()),
            supervisor: "synthetic",
            purpose: Purpose::ServerCommand,
            project_id: Some("synthetic".into()),
            session_id: None,
            binary_revision: None,
        };
        // If a child were launched, an empty argv would report launch failure
        // instead of the terminal cancellation these paths must preserve.
        for already_cancelled in [true, false] {
            let job = store
                .create(NewJob {
                    checkout_id: checkout.into(),
                    kind: JobKind {
                        family: ProducerFamily::Owned,
                        name: "synthetic".into(),
                    },
                    title: "Synthetic command".into(),
                    job_key: "synthetic".into(),
                    capabilities: Capabilities {
                        cancel: true,
                        ..Default::default()
                    },
                    ticket: None,
                    external: None,
                    retry_of: None,
                    url: None,
                })
                .unwrap();
            if already_cancelled {
                store.request_cancel(checkout, &job.id).unwrap();
            }
            let stopping = AtomicBool::new(!already_cancelled);
            let mut observed = Vec::new();
            let result = execute(
                &store,
                job.clone(),
                OwnedJobLaunch {
                    command: &[],
                    cwd: home.path(),
                    journal: &journal,
                    stopping: Some(&stopping),
                },
                Ok(()),
                None,
                |job| {
                    observed.push(job.status);
                    Ok(())
                },
            );
            assert!(result.is_err());
            assert_eq!(observed, [Status::Cancelled]);
            assert_eq!(
                store.get(checkout, &job.id).unwrap().status,
                Status::Cancelled
            );
        }
        assert!(journal.journal.list().unwrap().is_empty());
    }

    // The Unix process-group owner is the process that can survive host exit.
    #[cfg(unix)]
    #[test]
    fn hs2_yt619z_host_shutdown_stops_child_while_checkout_lock_is_held() {
        use hotsheet_process_journal::process_liveness::pid_alive;

        // Pause at a real output line immediately before the producer's store
        // update, so the test holds the actual lock before the write begins.
        struct PauseAtOutput {
            seen: mpsc::Sender<()>,
            resume: Receiver<()>,
        }
        impl OwnedProgress for PauseAtOutput {
            fn line(&mut self, _: &str) -> bool {
                if self.seen.send(()).is_ok() {
                    let _ = self.resume.recv_timeout(Duration::from_secs(10)); // A fixture failure must not block unwind.
                }
                false
            }
            fn update(&mut self) -> Option<JobUpdate> {
                None
            }
            fn finish(&mut self, _: bool, _: bool) {}
        }

        let home = tempfile::tempdir().unwrap();
        let store = JobStore::at(home.path());
        let checkout = "synthetic-0123456789ab";
        let journal = LaunchContext {
            journal: ProcessJournal::at(home.path()),
            supervisor: "synthetic",
            purpose: Purpose::ServerCommand,
            project_id: Some("synthetic".into()),
            session_id: None,
            binary_revision: None,
        };
        let job = store
            .create(NewJob {
                checkout_id: checkout.into(),
                kind: JobKind {
                    family: ProducerFamily::Owned,
                    name: "synthetic".into(),
                },
                title: "Synthetic command".into(),
                job_key: "synthetic".into(),
                capabilities: Capabilities {
                    cancel: true,
                    ..Default::default()
                },
                ticket: None,
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let stopping = AtomicBool::new(false);
        let command = [
            OsString::from("/bin/sh"),
            OsString::from("-c"),
            OsString::from("printf 'synthetic output\n'; exec /bin/sleep 30"),
        ];
        let (seen_tx, seen_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let mut progress = PauseAtOutput {
            seen: seen_tx,
            resume: resume_rx,
        };
        let (gone_while_locked, journal_killed_while_locked, before_release, result) =
            std::thread::scope(|scope| {
                let producer = scope.spawn(|| {
                    execute(
                        &store,
                        job.clone(),
                        OwnedJobLaunch {
                            command: &command,
                            cwd: home.path(),
                            journal: &journal,
                            stopping: Some(&stopping),
                        },
                        Ok(()),
                        Some(&mut progress),
                        |_| Ok(()),
                    )
                });
                let ready = seen_rx.recv_timeout(Duration::from_secs(10));
                if ready.is_err() {
                    stopping.store(true, Ordering::Release);
                    drop(resume_tx);
                    drop(producer.join().unwrap()); // Report the earlier fixture failure below.
                    panic!("the real child did not reach its first output line");
                }
                let record = journal.journal.list().unwrap().pop().unwrap();
                let lock_file =
                    std::fs::File::open(store.checkout_dir(checkout).unwrap().join(".lock"))
                        .unwrap();
                let lock = hotsheet_ticketing::FileLock::acquire(lock_file).unwrap();
                let alive_before_stop = pid_alive(record.pid);
                stopping.store(true, Ordering::Release);
                resume_tx.send(()).unwrap();
                let deadline = Instant::now() + Duration::from_secs(2);
                let (gone, journal_killed) = loop {
                    let gone = !pid_alive(record.pid);
                    let journal_killed = journal.journal.list().unwrap().iter().any(|entry| {
                        entry.launch_id == record.launch_id
                            && entry.exit_reason == Some(ExitReason::Killed)
                    });
                    if (gone && journal_killed) || Instant::now() >= deadline {
                        break (gone, journal_killed);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                };
                let before_release = store.get(checkout, &job.id).unwrap();
                // Release before joining or asserting; old code must fail rather than hang.
                drop(lock);
                let result = producer.join().unwrap();
                (
                    alive_before_stop && gone,
                    journal_killed,
                    before_release,
                    result,
                )
            });
        assert!(
            gone_while_locked,
            "host shutdown left the child running behind the checkout lock"
        );
        assert!(
            journal_killed_while_locked,
            "journal was not settled before waiting on cancellation"
        );
        assert_eq!(before_release.status, Status::Running);
        assert!(result.is_err());
        let finished = store.get(checkout, &job.id).unwrap();
        assert_eq!(finished.status, Status::Cancelled);
        assert_eq!(
            finished
                .outcome
                .unwrap()
                .refs
                .get("feed_incomplete")
                .map(String::as_str),
            Some("true")
        );
        let record = journal.journal.list().unwrap().pop().unwrap();
        assert_eq!(record.exit_reason, Some(ExitReason::Killed));
        assert_eq!(
            finished.lease.unwrap().launch_id.as_deref(),
            Some(record.launch_id.as_str())
        );
    }
}
