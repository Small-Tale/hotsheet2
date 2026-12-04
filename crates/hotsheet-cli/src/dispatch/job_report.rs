//! Headless reported producers and inspection (HS2-V4Q2MA).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Args;
use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, Change, ChangeWaiter, FeedLine, FinalStatus, FlatStep,
    Job, JobKind, JobStore, JobUpdate, LeaseToken, NewJob, Outcome, ProducerFamily, ProgressReport,
    Status, TicketLink,
};
use serde::{Deserialize, Serialize};

use super::jobs::{job_view, print_json, resolve_checkout_id};

#[derive(Args)]
pub(crate) struct JobRef {
    pub id: String,
    #[arg(long, default_value = ".")]
    pub checkout: String,
}

#[derive(Args)]
pub(crate) struct ProducerArgs {
    #[command(flatten)]
    pub job: JobRef,
    /// Owner returned by job start; required on every producer write.
    #[arg(long)]
    owner: String,
    #[arg(long)]
    generation: u64,
}

impl ProducerArgs {
    fn token(&self) -> LeaseToken {
        LeaseToken {
            owner: self.owner.clone(),
            generation: self.generation,
        }
    }
}

#[derive(Args)]
pub(crate) struct StartArgs {
    #[arg(long)]
    title: String,
    #[arg(long, default_value = "reported")]
    job_key: String,
    #[arg(long, default_value = ".")]
    checkout: String,
    /// Qualified connection_id:native_id of the spawning ticket.
    #[arg(long)]
    ticket: Option<String>,
    /// Informational producer PID; never used alone to signal a process.
    #[arg(long, conflicts_with = "launch_id", value_parser = clap::value_parser!(u32).range(1..))]
    pid: Option<u32>,
    /// Existing unended process-journal launch identity.
    #[arg(long)]
    launch_id: Option<String>,
    /// Cancellation command as a JSON argv array, e.g. '["tool","stop","id"]'.
    #[arg(long)]
    cancel_hook: Option<String>,
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=300))]
    cancel_timeout_seconds: u64,
}

#[derive(Args)]
pub(crate) struct StepArgs {
    #[command(flatten)]
    producer: ProducerArgs,
    #[arg(long)]
    step: String,
    #[arg(long)]
    label: String,
    #[arg(long)]
    parent: Option<String>,
    #[arg(long, default_value = "active", value_parser = ["pending", "active", "succeeded", "failed", "cancelled", "skipped"])]
    status: String,
    #[arg(long)]
    done: Option<u64>,
    #[arg(long)]
    total: Option<u64>,
    #[arg(long)]
    unit: Option<String>,
    #[arg(long, default_value_t = 1)]
    weight: u32,
    #[arg(long)]
    report_seq: Option<u64>,
}

#[derive(Args)]
pub(crate) struct ProgressArgs {
    #[command(flatten)]
    producer: ProducerArgs,
    #[arg(long)]
    step: String,
    #[arg(long)]
    done: u64,
    #[arg(long, conflicts_with = "clear_total")]
    total: Option<u64>,
    #[arg(long)]
    clear_total: bool,
    #[arg(long)]
    unit: Option<String>,
    #[arg(long)]
    report_seq: Option<u64>,
}

#[derive(Args)]
pub(crate) struct FeedArgs {
    #[command(flatten)]
    producer: ProducerArgs,
    #[arg(required_unless_present = "stdin", conflicts_with = "stdin")]
    text: Option<String>,
    /// Read at most 1 MiB from stdin; longer input is refused.
    #[arg(long)]
    stdin: bool,
    #[arg(long, default_value = "info", value_parser = ["out", "err", "info"])]
    stream: String,
    #[arg(long)]
    report_seq: Option<u64>,
}

#[derive(Args)]
pub(crate) struct FinishArgs {
    #[command(flatten)]
    producer: ProducerArgs,
    #[arg(long, value_parser = ["succeeded", "failed", "cancelled"])]
    status: String,
    #[arg(long)]
    summary: Option<String>,
}

#[derive(Args)]
pub(crate) struct TailArgs {
    #[command(flatten)]
    job: JobRef,
    #[arg(long, default_value_t = 0)]
    after: u64,
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u32).range(1..=1000))]
    limit: u32,
    #[arg(long)]
    follow: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Control {
    version: u32,
    pid: Option<u32>,
    hook: Option<Vec<String>>,
    cwd: PathBuf,
    timeout_seconds: u64,
    attempted_request_ms: Option<u64>,
}

pub(super) fn ticket_link(reference: Option<&str>) -> Result<Option<TicketLink>> {
    reference
        .map(|reference| {
            let (connection_id, native_id) = reference
                .split_once(':')
                .filter(|(connection, native)| !connection.is_empty() && !native.is_empty())
                .context("ticket must be connection_id:native_id")?;
            Ok(TicketLink {
                connection_id: connection_id.into(),
                native_id: native_id.into(),
            })
        })
        .transpose()
}

pub(super) fn new_job(
    checkout_id: String,
    title: String,
    key: String,
    ticket: Option<TicketLink>,
    family: ProducerFamily,
    cancel: bool,
) -> NewJob {
    NewJob {
        checkout_id,
        title,
        job_key: key,
        kind: JobKind {
            name: match family {
                ProducerFamily::Owned => "command",
                _ => "reported",
            }
            .into(),
            family,
        },
        capabilities: Capabilities {
            cancel,
            retry: false,
            open_url: false,
        },
        ticket,
        external: None,
        retry_of: None,
        url: None,
    }
}

pub(super) fn start(home: &Path, args: StartArgs) -> Result<()> {
    let checkout = resolve_checkout_id(home, &args.checkout)?;
    let hook = args
        .cancel_hook
        .as_deref()
        .map(serde_json::from_str::<Vec<String>>)
        .transpose()
        .context("cancel hook must be a JSON argv array")?;
    if hook.as_ref().is_some_and(|argv| {
        argv.is_empty()
            || argv[0].is_empty()
            || argv.len() > 128
            || argv.iter().map(String::len).sum::<usize>() > 32_768
    }) {
        bail!("cancel hook must have a program and bounded arguments");
    }
    let journal = hotsheet_process_journal::ProcessJournal::at(home);
    let launch_id = if let Some(id) = args.launch_id {
        let record = journal
            .list()?
            .into_iter()
            .find(|record| record.launch_id == id)
            .context("launch identity not found")?;
        if record.ended_ms.is_some() {
            bail!("launch identity has already ended");
        }
        Some(id)
    } else {
        None
    };
    let control = Control {
        version: 1,
        pid: args.pid,
        hook,
        cwd: std::env::current_dir()?,
        timeout_seconds: args.cancel_timeout_seconds,
        attempted_request_ms: None,
    };
    let store = JobStore::at(home);
    let job = store.create(new_job(
        checkout.clone(),
        args.title,
        args.job_key,
        ticket_link(args.ticket.as_deref())?,
        ProducerFamily::Reported,
        control.hook.is_some(),
    ))?;
    let (job, token) = store.acquire(
        &checkout,
        &job.id,
        Acquire {
            owner: format!("reported-{}", ulid::Ulid::new()),
            status: ActiveStatus::Running,
            launch_id,
            external: None,
        },
    )?;
    if let Err(error) = save_control(&control_path(&store, &checkout, &job.id)?, &control) {
        store.finish(
            &checkout,
            &job.id,
            &token,
            FinalStatus::Failed,
            Outcome {
                summary: Some("Producer registration failed".into()),
                refs: BTreeMap::new(),
            },
        )?;
        return Err(error);
    }
    let mut view = job_view(&job, store.now_ms())?;
    view["producer_token"] = serde_json::to_value(token)?;
    print_json(&view)
}

fn reported(home: &Path, args: &ProducerArgs) -> Result<(JobStore, String)> {
    let checkout = resolve_checkout_id(home, &args.job.checkout)?;
    let store = JobStore::at(home);
    if store.get(&checkout, &args.job.id)?.kind.family != ProducerFamily::Reported {
        bail!("producer commands require a reported Job");
    }
    Ok((store, checkout))
}

pub(super) fn step(home: &Path, args: StepArgs) -> Result<()> {
    let (store, checkout) = reported(home, &args.producer)?;
    let job = store.report_step(
        &checkout,
        &args.producer.job.id,
        &args.producer.token(),
        FlatStep {
            id: args.step,
            label: args.label,
            parent: args.parent,
            status: serde_json::from_value(args.status.into())?,
            done: args.done,
            total: args.total,
            unit: args.unit,
            weight: args.weight,
        },
        args.report_seq,
    )?;
    print_json(&job_view(&job, store.now_ms())?)
}

pub(super) fn progress(home: &Path, args: ProgressArgs) -> Result<()> {
    let (store, checkout) = reported(home, &args.producer)?;
    let job = store.report_progress(
        &checkout,
        &args.producer.job.id,
        &args.producer.token(),
        ProgressReport {
            step_id: args.step,
            done: args.done,
            total: if args.clear_total {
                Change::Clear
            } else {
                args.total.map_or(Change::Keep, Change::Set)
            },
            unit: args.unit.map_or(Change::Keep, Change::Set),
            report_seq: args.report_seq,
        },
    )?;
    print_json(&job_view(&job, store.now_ms())?)
}

pub(super) fn feed(home: &Path, args: FeedArgs) -> Result<()> {
    let (store, checkout) = reported(home, &args.producer)?;
    let text = if args.stdin {
        let mut bytes = Vec::new();
        std::io::stdin().take(1_048_577).read_to_end(&mut bytes)?;
        if bytes.len() > 1_048_576 {
            bail!("feed input exceeds 1 MiB");
        }
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        args.text.unwrap_or_default()
    };
    let stream = serde_json::from_value(args.stream.into())?;
    let lines = text
        .lines()
        .map(|line| FeedLine {
            stream,
            text: line.to_owned(),
        })
        .collect();
    let job = store.update(
        &checkout,
        &args.producer.job.id,
        &args.producer.token(),
        JobUpdate {
            feed: lines,
            report_seq: args.report_seq,
            ..JobUpdate::default()
        },
    )?;
    print_json(&job_view(&job, store.now_ms())?)
}

pub(super) fn finish(home: &Path, args: FinishArgs) -> Result<()> {
    let (store, checkout) = reported(home, &args.producer)?;
    let outcome = Outcome {
        summary: args.summary,
        refs: BTreeMap::new(),
    };
    let token = args.producer.token();
    let job = if args.status == "cancelled" {
        store.confirm_cancel(&checkout, &args.producer.job.id, &token, outcome)?
    } else {
        store.finish(
            &checkout,
            &args.producer.job.id,
            &token,
            if args.status == "succeeded" {
                FinalStatus::Succeeded
            } else {
                FinalStatus::Failed
            },
            outcome,
        )?
    };
    print_json(&job_view(&job, store.now_ms())?)
}

pub(super) fn tail(home: &Path, args: TailArgs) -> Result<()> {
    let checkout = resolve_checkout_id(home, &args.job.checkout)?;
    let store = JobStore::at(home);
    let directory = store.checkout_dir(&checkout)?;
    let waiter = if args.follow {
        Some(ChangeWaiter::starting(&[&directory])?)
    } else {
        None
    };
    let mut cursor = args.after;
    loop {
        // Read terminal state before the page: a producer finishing between reads
        // must not make us exit before reading its final appended entries.
        let job = store.get(&checkout, &args.job.id)?;
        let page = store.read_feed(&checkout, &args.job.id, cursor, args.limit as usize)?;
        let changed = !page.entries.is_empty() || page.gap.is_some();
        cursor = page.cursor;
        if changed || !args.follow {
            println!("{}", serde_json::to_string(&page)?);
            std::io::stdout().flush()?;
        }
        if !args.follow {
            break;
        }
        if cursor < job.feed.next_seq.saturating_sub(1) && changed {
            continue;
        }
        if job.status.is_finished() {
            break;
        }
        if let Some(waiter) = &waiter {
            waiter.wait(Duration::from_secs(1));
        }
    }
    Ok(())
}

pub(super) fn dismiss(home: &Path, args: JobRef) -> Result<()> {
    let checkout = resolve_checkout_id(home, &args.checkout)?;
    JobStore::at(home).dismiss(&checkout, &args.id)?;
    print_json(&serde_json::json!({"id": args.id, "dismissed": true}))
}

pub(super) fn cancel(home: &Path, args: JobRef) -> Result<()> {
    let checkout = resolve_checkout_id(home, &args.checkout)?;
    let store = JobStore::at(home);
    let job = store.get(&checkout, &args.id)?;
    let mut job = if job.status == Status::Cancelled {
        job
    } else {
        store.request_cancel(&checkout, &args.id)?
    };
    if job.kind.family == ProducerFamily::Reported && job.status.is_active() {
        job = cancel_reported(&store, &checkout, &args.id)?;
    } else if job.kind.family == ProducerFamily::Watch && job.status.is_active() {
        super::jobs::ensure_default_monitor(home)?;
    }
    print_json(&job_view(&job, store.now_ms())?)
}

fn control_path(store: &JobStore, checkout: &str, id: &str) -> Result<PathBuf> {
    // Validate the id through the store before joining it to a path.
    store.get(checkout, id)?;
    Ok(store
        .checkout_dir(checkout)?
        .join(id)
        .join("producer-control.json"))
}

fn save_control(path: &Path, control: &Control) -> Result<()> {
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().context("control directory missing")?)?;
    serde_json::to_writer(&mut temp, control)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    hotsheet_sync::files::persist(temp, path)?;
    #[cfg(unix)]
    File::open(path.parent().context("control directory missing")?)?.sync_all()?;
    Ok(())
}

fn cancel_reported(store: &JobStore, checkout: &str, id: &str) -> Result<Job> {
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
        let mut control: Control = serde_json::from_slice(&bytes)?;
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
        super::job_run::run_hook(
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
        Ok(store.update(
            checkout,
            id,
            &token,
            JobUpdate {
                cancel_failed: Some(
                    "Producer cancellation failed or could not be confirmed".into(),
                ),
                ..JobUpdate::default()
            },
        )?)
    }
}
