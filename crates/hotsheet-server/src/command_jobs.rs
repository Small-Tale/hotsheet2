//! Configured program commands are owned Jobs (HS2-YT619Z). The JobStore is the
//! sole run/output/outcome authority. This small host-local group owns only the
//! running producer threads so quiescence and server shutdown can wait for them.
//! A scheduled shell or program occurrence (HS2-8J7ZRF) runs through the same group and
//! learns the finished record through [`Finished`].

use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FinalStatus, Job, JobError, JobKind, JobStore, JobView,
    MAX_TITLE, NewJob, Outcome, PROJECT_COMMAND_KIND, ProducerFamily, Status, TicketLink,
};
use hotsheet_launch::owned_job::{self, OwnedJobLaunch};
use hotsheet_process_journal::LaunchContext;
use hotsheet_sync::{CondvarExt, LockExt};
use sha2::{Digest, Sha256};

use crate::commands::PreparedCommand;

/// The exact configured id is stable through definition edits, and may be arbitrarily long
/// or contain Unicode in old settings. Hash it rather than changing the supported id range
/// or putting an unbounded identifier into the persisted Job key.
pub(crate) fn job_key(command_id: &str) -> String {
    format!(
        "{PROJECT_COMMAND_KIND}:{:x}",
        Sha256::digest(command_id.as_bytes())
    )
}

/// The definition keeps its full title. Job display text is bounded and single-line, like
/// every other Job producer; never discard an otherwise valid definition because its label
/// is long or includes a line break.
fn job_title(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        return "Program command".into();
    }
    if clean.len() <= MAX_TITLE {
        return clean.into();
    }
    let mut end = MAX_TITLE - '…'.len_utf8();
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &clean[..end])
}

/// Called once with the Job's final record (or `None` when it cannot be read) after the
/// producer stops, including when no producer thread could start (HS2-8J7ZRF).
pub(crate) type Finished = Box<dyn FnOnce(Option<Job>) + Send + 'static>;

/// What a started Job is tied to: the qualified ticket it writes its result note on,
/// and the callback that sees its final record (HS2-8J7ZRF).
#[derive(Default)]
pub(crate) struct JobLinks {
    pub(crate) ticket: Option<TicketLink>,
    pub(crate) finished: Option<Finished>,
}

#[derive(Default)]
pub(crate) struct ProgramJobs {
    active: Mutex<usize>,
    changed: Condvar,
    stopping: AtomicBool,
}

struct ActiveProducer(Arc<ProgramJobs>);

impl Drop for ActiveProducer {
    fn drop(&mut self) {
        let mut active = self.0.active.lock_or_recover();
        *active -= 1;
        self.0.changed.notify_all();
    }
}

#[derive(Debug)]
pub(crate) enum StartError {
    Stopping,
    Job(JobError),
}

impl From<JobError> for StartError {
    fn from(error: JobError) -> Self {
        Self::Job(error)
    }
}

impl ProgramJobs {
    pub(crate) fn active(&self) -> usize {
        *self.active.lock_or_recover()
    }

    pub(crate) fn stop(&self) {
        // Fence the create/register boundary as well as running producers. The
        // worker checks this flag before spawn and during its normal bounded wait.
        let _active = self.active.lock_or_recover();
        self.stopping.store(true, Ordering::Release);
    }

    pub(crate) fn wait(&self, grace: Duration) -> bool {
        let active = self.active.lock_or_recover();
        let (active, _) = self
            .changed
            .wait_timeout_while_or_recover(active, grace, |count| *count > 0);
        *active == 0
    }

    pub(crate) fn start(
        self: &Arc<Self>,
        store: JobStore,
        checkout_id: String,
        command: PreparedCommand,
        links: JobLinks,
        journal: LaunchContext,
        announce: impl Fn() + Send + Sync + 'static,
    ) -> Result<JobView, StartError> {
        let JobLinks { ticket, finished } = links;
        let mut active = self.active.lock_or_recover();
        if self.stopping.load(Ordering::Acquire) {
            return Err(StartError::Stopping);
        }
        *active += 1;
        let guard = ActiveProducer(self.clone());
        drop(active);
        let job = store.create(NewJob {
            checkout_id,
            kind: JobKind {
                family: ProducerFamily::Owned,
                name: PROJECT_COMMAND_KIND.into(),
            },
            job_key: job_key(&command.definition.id),
            title: job_title(&command.definition.title),
            capabilities: Capabilities {
                cancel: true,
                ..Capabilities::default()
            },
            ticket,
            external: None,
            retry_of: None,
            url: None,
        })?;
        let producer_store = store.clone();
        let producer_job = job.clone();
        let announce = Arc::new(announce);
        let producer_announce = announce.clone();
        // Shared so a refused producer thread still reports the settled record.
        let finished = Arc::new(Mutex::new(finished));
        let producer_finished = finished.clone();
        let spawned = std::thread::Builder::new()
            .name("project-command-job".into())
            .spawn(move || {
                let argv: Vec<OsString> = std::iter::once(command.program)
                    .chain(command.args)
                    .map(OsString::from)
                    .collect();
                let result = owned_job::execute(
                    &producer_store,
                    producer_job.clone(),
                    OwnedJobLaunch {
                        command: &argv,
                        cwd: &command.root,
                        journal: &journal,
                        stopping: Some(&guard.0.stopping),
                    },
                    Ok(()),
                    None,
                    |_| {
                        producer_announce();
                        Ok(())
                    },
                );
                // Outcomes are already recorded on expected failure or cancellation. A
                // producer interruption stays observable through the normal lost-lease path.
                let incomplete = producer_store
                    .get(&producer_job.checkout_id, &producer_job.id)
                    .is_ok_and(|job| !job.status.is_finished());
                if result.is_err() && incomplete {
                    tracing::warn!(
                        job_id = %producer_job.id,
                        "configured command Job producer interrupted"
                    );
                }
                producer_announce();
                if let Some(finished) = producer_finished.lock_or_recover().take() {
                    finished(
                        producer_store
                            .get(&producer_job.checkout_id, &producer_job.id)
                            .ok(),
                    );
                }
            });
        let receipt = if spawned.is_err() {
            // No child was started; settle the durable record rather than leave a
            // permanently queued Job when the OS refuses the producer thread.
            let settled = fail_unstarted(&store, &job);
            if let Some(finished) = finished.lock_or_recover().take() {
                finished(settled.as_ref().ok().cloned());
            }
            settled?
        } else {
            job
        };
        announce();
        Ok(receipt.view(store.now_ms()))
    }
}

fn fail_unstarted(store: &JobStore, job: &Job) -> Result<Job, JobError> {
    let acquired = store.acquire(
        &job.checkout_id,
        &job.id,
        Acquire {
            owner: format!("command-{}", job.id),
            status: ActiveStatus::Running,
            launch_id: None,
            external: None,
        },
    );
    let (active, token) = match acquired {
        Ok(active) => active,
        Err(error) => {
            let current = store.get(&job.checkout_id, &job.id)?;
            if current.status == Status::Cancelled {
                return Ok(current);
            }
            return Err(error);
        }
    };
    if active.cancel_requested_ms.is_some() {
        return store.confirm_cancel(&job.checkout_id, &job.id, &token, Outcome::default());
    }
    store.finish(
        &job.checkout_id,
        &job.id,
        &token,
        FinalStatus::Failed,
        Outcome {
            summary: Some("Command worker could not start".into()),
            ..Outcome::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_yt619z_job_key_preserves_arbitrary_command_ids_and_bounded_titles() {
        assert_eq!(
            job_key("build"),
            "project-command:44575cf5b28512d75644bf54a517dcef304ff809fd511747621b4d64f19aac66"
        );
        assert_ne!(job_key("build"), job_key("Build"));
        let long = "synthetic-é".repeat(100);
        assert_ne!(job_key(&long), job_key(&format!("{long}x")));
        assert_eq!(job_key(&long).len(), "project-command:".len() + 64);
        let title = job_title(&format!("  {long}\n\t "));
        assert!(title.len() <= MAX_TITLE);
        assert!(title.ends_with('…'));
        assert_eq!(job_title("Synthetic\ncommand"), "Synthetic command");
        assert_eq!(job_title(" \n\t "), "Program command");
    }
}
