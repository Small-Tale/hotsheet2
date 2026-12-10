//! Typed reported-Job workflow shared by MCP and HTTP (HS2-B2PAVJ).
use std::path::Path;

use anyhow::{Context, Result, bail};
use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, Change, FeedStream, FinalStatus, FlatStep, Job, JobKind,
    JobStore, LeaseToken, NewJob, Outcome, ProducerFamily, ProgressReport, TicketLink,
};
use serde::Deserialize;
use serde_json::Value;

use crate::job_control::ReportedControl;

fn hook_timeout() -> u64 {
    30
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Report {
    Start {
        title: String,
        job_key: String,
        ticket: Option<TicketLink>,
        pid: Option<u32>,
        launch_id: Option<String>,
        cancel_hook: Option<Vec<String>>,
        #[serde(default = "hook_timeout")]
        cancel_timeout_seconds: u64,
    },
    Step {
        id: String,
        producer_token: LeaseToken,
        step: FlatStep,
        report_seq: Option<u64>,
    },
    Progress {
        id: String,
        producer_token: LeaseToken,
        step: String,
        done: u64,
        total: Option<u64>,
        #[serde(default)]
        clear_total: bool,
        unit: Option<String>,
        report_seq: Option<u64>,
    },
    Feed {
        id: String,
        producer_token: LeaseToken,
        text: String,
        stream: FeedStream,
        report_seq: Option<u64>,
    },
    Finish {
        id: String,
        producer_token: LeaseToken,
        status: FinishStatus,
        summary: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishStatus {
    Succeeded,
    Failed,
    Cancelled,
}

fn reported(store: &JobStore, checkout: &str, id: &str) -> Result<()> {
    if store.get(checkout, id)?.kind.family != ProducerFamily::Reported {
        bail!("producer commands require a reported Job");
    }
    Ok(())
}

/// All paths and process controls belong to the hosting checkout, never the MCP caller.
pub fn report(home: &Path, checkout: &str, cwd: &Path, request: Report) -> Result<Value> {
    let store = JobStore::at(home);
    let job = match request {
        Report::Start {
            title,
            job_key,
            ticket,
            pid,
            launch_id,
            cancel_hook,
            cancel_timeout_seconds,
        } => {
            if let Some(id) = &launch_id {
                let record = hotsheet_process_journal::ProcessJournal::at(home)
                    .list()?
                    .into_iter()
                    .find(|record| &record.launch_id == id)
                    .context("launch identity not found")?;
                if record.ended_ms.is_some() {
                    bail!("launch identity has already ended");
                }
            }
            let control =
                ReportedControl::new(pid, cancel_hook, cwd.to_path_buf(), cancel_timeout_seconds)?;
            let job = store.create(NewJob {
                checkout_id: checkout.into(),
                title,
                job_key,
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "reported".into(),
                },
                capabilities: Capabilities {
                    cancel: control.can_cancel(),
                    ..Capabilities::default()
                },
                ticket,
                external: None,
                retry_of: None,
                url: None,
            })?;
            let (job, token) = store.acquire(
                checkout,
                &job.id,
                Acquire {
                    owner: format!("reported-{}", ulid::Ulid::new()),
                    status: ActiveStatus::Running,
                    launch_id,
                    external: None,
                },
            )?;
            if let Err(error) = control.register(&store, checkout, &job.id) {
                store.finish(
                    checkout,
                    &job.id,
                    &token,
                    FinalStatus::Failed,
                    Outcome {
                        summary: Some("Producer registration failed".into()),
                        ..Outcome::default()
                    },
                )?;
                return Err(error);
            }
            let mut answer = serde_json::to_value(job.view(store.now_ms()))?;
            answer["producer_token"] = serde_json::to_value(token)?;
            return Ok(answer);
        }
        Report::Step {
            id,
            producer_token,
            step,
            report_seq,
        } => {
            reported(&store, checkout, &id)?;
            store.report_step(checkout, &id, &producer_token, step, report_seq)?
        }
        Report::Progress {
            id,
            producer_token,
            step,
            done,
            total,
            clear_total,
            unit,
            report_seq,
        } => {
            if clear_total && total.is_some() {
                bail!("total and clear_total are mutually exclusive");
            }
            reported(&store, checkout, &id)?;
            store.report_progress(
                checkout,
                &id,
                &producer_token,
                ProgressReport {
                    step_id: step,
                    done,
                    total: if clear_total {
                        Change::Clear
                    } else {
                        total.map_or(Change::Keep, Change::Set)
                    },
                    unit: unit.map_or(Change::Keep, Change::Set),
                    report_seq,
                },
            )?
        }
        Report::Feed {
            id,
            producer_token,
            text,
            stream,
            report_seq,
        } => {
            if text.len() > hotsheet_jobs::MAX_FEED_REPORT_BYTES {
                bail!("feed input exceeds 1 MiB");
            }
            reported(&store, checkout, &id)?;
            // HS2-3HV327: the whole report in one atomic append, past the 256-line batch.
            store.append_feed(
                checkout,
                &id,
                &producer_token,
                hotsheet_jobs::report_lines(&text, stream),
                report_seq,
            )?
        }
        Report::Finish {
            id,
            producer_token,
            status,
            summary,
        } => {
            reported(&store, checkout, &id)?;
            let outcome = Outcome {
                summary,
                ..Outcome::default()
            };
            match status {
                FinishStatus::Cancelled => {
                    store.confirm_cancel(checkout, &id, &producer_token, outcome)?
                }
                FinishStatus::Succeeded => store.finish(
                    checkout,
                    &id,
                    &producer_token,
                    FinalStatus::Succeeded,
                    outcome,
                )?,
                FinishStatus::Failed => {
                    store.finish(checkout, &id, &producer_token, FinalStatus::Failed, outcome)?
                }
            }
        }
    };
    view(&store, &job)
}

fn view(store: &JobStore, job: &Job) -> Result<Value> {
    Ok(serde_json::to_value(job.view(store.now_ms()))?)
}

/// Headless counterpart of the hosting server's Job routes (HS2-B2PAVJ).
pub fn request(
    home: &Path,
    checkout: &str,
    cwd: &Path,
    method: &str,
    suffix: &str,
    query: &[(String, String)],
    body: Value,
) -> Result<Value> {
    use crate::job_monitor::{DetachedJobMonitor, JobMonitor};
    use hotsheet_jobs::{JournalProbe, NoProbe, Status};
    let store = JobStore::at(home);
    if method == "POST" && suffix == "/report" {
        let reply = report(home, checkout, cwd, serde_json::from_value(body)?);
        // HS2-BDH12X: without a server, the call that finished a Job delivers its result
        // note. A delivery problem leaves the result pending and never fails the report.
        if reply.is_ok() {
            let _ = crate::job_results::deliver_checkout(home, &store, checkout); // stays pending on failure
        }
        return reply;
    }
    if method == "GET" {
        match JournalProbe::load(&hotsheet_process_journal::ProcessJournal::at(home)) {
            Ok(probe) => store.reconcile(checkout, &probe)?,
            Err(_) => store.reconcile(checkout, &NoProbe)?,
        };
        if suffix.is_empty() {
            let listing = store.list(checkout)?;
            return Ok(serde_json::json!({
                "checkout_id":checkout,
                "jobs":listing.jobs.iter().map(|job| job.view(store.now_ms())).collect::<Vec<_>>(),
                "unreadable":listing.unreadable,
            }));
        }
        let id = suffix.strip_prefix('/').context("Job id required")?;
        if let Some(id) = id.strip_suffix("/feed") {
            let number = |name, default| -> Result<u64> {
                query
                    .iter()
                    .find(|(key, _)| key == name)
                    .map_or(Ok(default), |(_, value)| Ok(value.parse()?))
            };
            let limit = number("limit", 200)?;
            if !(1..=1000).contains(&limit) {
                bail!("feed limit must be 1–1000");
            }
            return Ok(serde_json::to_value(store.read_feed(
                checkout,
                id,
                number("after", 0)?,
                limit as usize,
            )?)?);
        }
        return view(&store, &store.get(checkout, id)?);
    }
    if method == "POST"
        && let Some(id) = suffix
            .strip_prefix('/')
            .and_then(|id| id.strip_suffix("/cancel"))
    {
        let mut job = store.get(checkout, id)?;
        if job.status != Status::Cancelled {
            job = store.request_cancel(checkout, id)?;
        }
        if job.status.is_active() {
            if job.kind.family == ProducerFamily::Reported {
                job = crate::job_control::cancel_reported(&store, checkout, id)?;
            } else if job.kind.family == ProducerFamily::Watch
                && let Some(monitor) = DetachedJobMonitor::automatic()
            {
                monitor.ensure(home)?;
            }
        }
        return view(&store, &job);
    }
    // HS2-R31A38: stop watching, as the hosting server's route does.
    if method == "POST"
        && let Some(id) = suffix
            .strip_prefix('/')
            .and_then(|id| id.strip_suffix("/stop-watching"))
    {
        let job = crate::job_control::request_stop_watching(&store, checkout, id)?;
        if job.status.is_active()
            && let Some(monitor) = DetachedJobMonitor::automatic()
        {
            monitor.ensure(home)?;
        }
        return view(&store, &job);
    }
    bail!("unsupported Job operation")
}
