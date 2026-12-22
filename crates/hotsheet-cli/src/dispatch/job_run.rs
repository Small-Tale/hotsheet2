//! Owned commands and bounded output capture (HS2-V4Q2MA).

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use anyhow::Result;
use clap::Args;
use hotsheet_jobs::{JobStore, ProducerFamily};
use hotsheet_launch::owned_job::{self, OwnedJobLaunch, OwnedProgress};
use hotsheet_process_journal::{LaunchContext, ProcessJournal, Purpose};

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
    let journal = LaunchContext {
        journal: ProcessJournal::at(home),
        supervisor: "hotsheet-cli",
        purpose: Purpose::CliExternal,
        project_id: Some(checkout),
        session_id: None,
        binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
    };
    owned_job::execute(
        store,
        job,
        OwnedJobLaunch {
            command: &recipe.command,
            cwd: &recipe.cwd,
            journal: &journal,
            stopping: None,
        },
        registered,
        progress
            .as_mut()
            .map(|progress| progress as &mut dyn OwnedProgress),
        |job| emit(job, store),
    )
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
