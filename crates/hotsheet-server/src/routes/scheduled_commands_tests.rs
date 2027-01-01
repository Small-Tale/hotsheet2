//! Real-flow tests for scheduled shell and program commands (HS2-8J7ZRF). Each test runs a
//! real server state over an isolated machine home, ticket store and checkout, and a real
//! configured command as an owned Job. Synthetic commands and data only.

use super::*;
use crate::routes::command_schedules::{deliver_pending_at, process_checkout};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_jobs::Status as JobStatus;
use hotsheet_ticketing::command_schedules::{
    CommandSchedule, Recurrence, RecurrenceKind, SETTING, ScheduleAction, ScheduleRecord,
};
use hotsheet_ticketing::{FsStore, Scope, StoreMetadata, TicketQuery};
use jiff::Timestamp;
use serde_json::json;
use tower::ServiceExt;

/// 2026-03-08 10:30 in New York (EDT): due for the daily 09:00 occurrence after the cursor.
const FIRST_RUN_S: i64 = 1_772_980_200;
const DAY_S: i64 = 86_400;

struct Fixture {
    root: tempfile::TempDir,
    state: AppState,
    checkout: String,
    store: FsStore,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("project")).unwrap();
        assert!(
            hotsheet_ticketing::git::launch("git")
                .args(["init", "-q"])
                .arg(root.path().join("project"))
                .status()
                .unwrap()
                .success()
        );
        let store =
            FsStore::init_git(root.path().join("tickets"), &StoreMetadata::new("SY")).unwrap();
        let state = Self::state_over(&root, &store);
        let checkout = state
            .checkout_registry
            .register(
                &root.path().join("project"),
                None,
                None,
                vec![root.path().join("tickets")],
            )
            .unwrap()
            .id;
        Self {
            root,
            state,
            checkout,
            store,
        }
    }

    /// A fresh server state over the same directories: a host restart.
    fn state_over(root: &tempfile::TempDir, store: &FsStore) -> AppState {
        AppState::new(store.clone(), "synthetic-secret".into())
            .unwrap()
            // The machine home's registry, which Job result delivery also reads.
            .with_machine_home(root.path().join("machine"))
    }

    fn restart(&mut self) {
        assert!(
            self.state
                .wait_for_program_jobs(std::time::Duration::from_secs(30))
        );
        self.state = Self::state_over(&self.root, &self.store);
    }

    fn settings(&self) -> Settings {
        self.state
            .checkout_registry
            .resolve(&self.checkout)
            .unwrap()
            .settings()
    }

    fn set_commands(&self, commands: serde_json::Value) {
        self.settings()
            .set("commands", commands, Scope::Local)
            .unwrap();
    }

    fn set_schedule(&self, action: Option<ScheduleAction>) {
        self.settings()
            .set(SETTING, json!([record(action)]), Scope::Local)
            .unwrap();
    }

    fn history(&self) -> Vec<OccurrenceResult> {
        records(&self.settings()).unwrap().remove(0).history
    }

    fn tickets(&self) -> Vec<hotsheet_model::Ticket> {
        ops::query(&self.store, &TicketQuery::default()).unwrap()
    }

    fn jobs(&self) -> Vec<Job> {
        JobStore::at(self.state.machine_home())
            .list(&self.checkout)
            .unwrap()
            .jobs
    }

    /// One scheduler pass at `seconds`: evaluate, then deliver, then let the Job finish.
    async fn pass(&self, seconds: i64) {
        process_checkout(
            &self.state,
            &self.checkout,
            Timestamp::from_second(seconds).unwrap(),
        )
        .unwrap();
        deliver_pending_at(&self.state, &self.checkout, seconds * 1000)
            .await
            .unwrap();
        assert!(
            self.state
                .wait_for_program_jobs(std::time::Duration::from_secs(30))
        );
    }

    fn complete_all(&self) {
        for ticket in self.tickets() {
            ops::update(
                &self.store,
                &ticket.id,
                crate::now(),
                ops::TicketPatch {
                    status: Some(Status::Completed),
                    ..Default::default()
                },
            )
            .unwrap();
        }
    }
}

fn shell(command: &str) -> serde_json::Value {
    json!([{"id":"nightly","title":"Nightly check","kind":"shell","command":command,
        "confirmation":"Run the synthetic nightly check?"}])
}

fn record(action: Option<ScheduleAction>) -> ScheduleRecord {
    ScheduleRecord {
        schedule: CommandSchedule {
            command_id: "nightly".into(),
            time_zone: "America/New_York".into(),
            local_time: "09:00".into(),
            action,
            paused: false,
            recurrence: Recurrence {
                kind: RecurrenceKind::Daily,
                date: None,
                start_date: Some("2026-03-07".into()),
                every: Some(1),
                weekdays: Vec::new(),
                on: None,
                month: None,
                dates: Vec::new(),
                end_date: None,
                count: None,
                include_dates: Vec::new(),
                exclude_dates: Vec::new(),
            },
        },
        last_processed_date: Some("2026-03-07".into()),
        last_processed_time: None,
        history: Vec::new(),
    }
}

fn worker_of(ticket: &hotsheet_model::Ticket) -> String {
    worker_id(&ticket.id.to_string())
}

/// The full Run Command flow: the occurrence ticket is claimed before the shell runs (the
/// command itself proves it by finding the scheduler's claim in the store), the command runs
/// as a ticket-linked Job, success completes the ticket and releases the claim, and the Job's
/// result note lands on that ticket.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_scheduled_shell_claims_then_runs_a_job_and_completes_on_success() {
    let fixture = Fixture::new();
    let store_dir = fixture.store.root().display().to_string();
    fixture.set_commands(shell(&format!(
        "grep -rqs hotsheet-command-scheduler- '{store_dir}'"
    )));
    fixture.set_schedule(None);
    fixture.pass(FIRST_RUN_S).await;

    let history = fixture.history();
    assert_eq!(history.len(), 1);
    let item = &history[0];
    assert_eq!(item.outcome, OccurrenceOutcome::Delivered, "{item:?}");
    assert_eq!(item.turn_completed, Some(true));
    assert_eq!(item.delivery_failure, None);
    let jobs = fixture.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(
        jobs[0].status,
        JobStatus::Succeeded,
        "claim was not visible to the run"
    );
    assert_eq!(item.job_id.as_deref(), Some(jobs[0].id.as_str()));
    let tickets = fixture.tickets();
    assert_eq!(tickets.len(), 1);
    let ticket = &tickets[0];
    assert_eq!(ticket.status, Status::Completed);
    assert_eq!(ticket.claimed_by, None);
    assert!(
        ticket
            .claim_history
            .iter()
            .any(|event| event.worker == worker_of(ticket))
    );
    let link = jobs[0].ticket.clone().unwrap();
    assert_eq!(
        format!("{}:{}", link.connection_id, link.native_id),
        item.ticket_id.clone().unwrap()
    );
    hotsheet_launch::job_results::deliver_checkout(
        fixture.state.machine_home(),
        &JobStore::at(fixture.state.machine_home()),
        &fixture.checkout,
    )
    .unwrap();
    let ticket = ops::query(&fixture.store, &TicketQuery::default())
        .unwrap()
        .remove(0);
    assert!(
        ticket
            .notes
            .iter()
            .any(|note| note.id.to_string() == jobs[0].id),
        "the Job result note is on the occurrence ticket"
    );
    // The next day's occurrence opens a new ticket: the completed one no longer blocks.
    fixture.pass(FIRST_RUN_S + DAY_S).await;
    assert_eq!(fixture.jobs().len(), 2);
    assert_eq!(fixture.tickets().len(), 2);
}

/// A failed run leaves its ticket open and unclaimed with an explaining note; that open
/// ticket skips the next occurrences without running anything, until it is completed.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_failed_run_stays_open_and_blocks_reruns_until_handled() {
    let fixture = Fixture::new();
    fixture.set_commands(shell("exit 3"));
    fixture.set_schedule(Some(ScheduleAction::RunCommand));
    fixture.pass(FIRST_RUN_S).await;

    let item = fixture.history().remove(0);
    assert_eq!(item.outcome, OccurrenceOutcome::DeliveryFailed);
    let failure = item.delivery_failure.clone().unwrap();
    assert_eq!(failure.stage, CommandDeliveryStage::AcceptedTurn);
    assert_eq!(failure.reason, "command_failed");
    assert_eq!(
        item.delivery_retry,
        Some(DeliveryRetry {
            failure_count: 1,
            retry_after_ms: None
        })
    );
    assert!(!item.delivery_due(i64::MAX), "a failed run never retries");
    assert_eq!(fixture.jobs()[0].status, JobStatus::Failed);
    let ticket = fixture.tickets().remove(0);
    assert!(ticket.status.is_active(), "{:?}", ticket.status);
    assert_eq!(ticket.claimed_by, None);
    assert!(
        ticket
            .notes
            .iter()
            .any(|note| note.summary.as_deref() == Some("Scheduled command failed"))
    );

    for day in 1..=2 {
        fixture.pass(FIRST_RUN_S + day * DAY_S).await;
    }
    let history = fixture.history();
    assert_eq!(history.len(), 3);
    assert!(
        history[1..]
            .iter()
            .all(|item| item.outcome == OccurrenceOutcome::SkippedOpenTicket
                && item.ticket_id == history[0].ticket_id)
    );
    assert_eq!(fixture.jobs().len(), 1, "a blocked occurrence runs nothing");

    // Handling the ticket lets the schedule continue with the next occurrence.
    fixture.complete_all();
    fixture.set_commands(shell("exit 0"));
    fixture.pass(FIRST_RUN_S + 3 * DAY_S).await;
    let last = fixture.history().pop().unwrap();
    assert_eq!(last.outcome, OccurrenceOutcome::Delivered);
    assert_eq!(last.turn_completed, Some(true));
    assert_eq!(fixture.jobs().len(), 2);
}

/// Create Ticket Only queues the occurrence ticket and never runs the command.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_create_ticket_only_queues_without_running() {
    let fixture = Fixture::new();
    fixture.set_commands(json!([{"id":"nightly","title":"Nightly build","program":"hotsheet-synthetic-missing-program"}]));
    fixture.set_schedule(Some(ScheduleAction::CreateTicket));
    fixture.pass(FIRST_RUN_S).await;
    let item = fixture.history().remove(0);
    assert_eq!(item.outcome, OccurrenceOutcome::Created);
    assert_eq!(item.turn_completed, None);
    assert!(fixture.jobs().is_empty());
    let ticket = fixture.tickets().remove(0);
    assert_eq!(ticket.status, Status::NotStarted);
    assert!(ticket.up_next);
    assert_eq!(ticket.claimed_by, None);
}

/// A ticket another worker holds waits: nothing runs until the claim is released.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_occurrence_waits_for_another_workers_claim() {
    let fixture = Fixture::new();
    fixture.set_commands(shell("exit 0"));
    fixture.set_schedule(None);
    process_checkout(
        &fixture.state,
        &fixture.checkout,
        Timestamp::from_second(FIRST_RUN_S).unwrap(),
    )
    .unwrap();
    let ticket = fixture.tickets().remove(0);
    let now = crate::now();
    ops::claim(
        &fixture.store,
        &ticket.id,
        &now,
        now.plus_minutes(30),
        "synthetic-person",
        None,
    )
    .unwrap();
    deliver_pending_at(&fixture.state, &fixture.checkout, FIRST_RUN_S * 1000)
        .await
        .unwrap();
    assert!(fixture.jobs().is_empty());
    assert_eq!(
        fixture.history()[0].outcome,
        OccurrenceOutcome::DeliveryPending
    );
    ops::release(
        &fixture.store,
        &ticket.id,
        crate::now(),
        "synthetic-person",
        false,
    )
    .unwrap();
    fixture.pass(FIRST_RUN_S).await;
    assert_eq!(fixture.jobs().len(), 1);
    assert_eq!(fixture.tickets()[0].status, Status::Completed);
}

async fn send(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("x-hotsheet-secret", "synthetic-secret")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

fn input(local_time: &str, action: Option<&str>) -> serde_json::Value {
    let mut body = json!({
        "time_zone": "America/New_York", "local_time": local_time,
        "recurrence": {"kind":"daily","start_date":"2026-03-07","every":1}
    });
    if let Some(action) = action {
        body["action"] = action.into();
    }
    body
}

/// The schedule API takes every command kind with the kind's actions; editing a schedule,
/// then its command, changes what the next occurrence runs.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_schedule_api_accepts_shell_and_program_then_edit_reschedules() {
    let fixture = Fixture::new();
    fixture.set_commands(json!([
        {"id":"nightly","title":"Nightly check","kind":"shell","command":"exit 0"},
        {"id":"review","title":"Review","kind":"ai","prompt":"Review synthetic work"}
    ]));
    let router = crate::app(fixture.state.clone());
    let path = format!("/checkouts/{}/command-schedules/nightly", fixture.checkout);
    let (status, saved) = send(&router, "PUT", &path, input("09:00", None)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["effective_action"], "run_command");
    for refused in ["new_ai_session", "reuse_or_new_ai_session"] {
        let (status, body) = send(&router, "PUT", &path, input("09:00", Some(refused))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let ai = format!("/checkouts/{}/command-schedules/review", fixture.checkout);
    let (status, _) = send(&router, "PUT", &ai, input("09:00", Some("run_command"))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Edit: Create Ticket Only at 11:00. The 10:30 pass runs nothing.
    let (status, saved) = send(&router, "PUT", &path, input("11:00", Some("create_ticket"))).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["effective_action"], "create_ticket");
    // Saving resets the cursor to the save instant; move it back to the fixture's day.
    let settings = fixture.settings();
    let mut stored = records(&settings).unwrap();
    stored[0].last_processed_date = Some("2026-03-07".into());
    settings.set(SETTING, json!(stored), Scope::Local).unwrap();
    fixture.pass(FIRST_RUN_S).await;
    assert!(
        fixture.history().is_empty(),
        "10:30 is before the edited 11:00"
    );
    fixture.pass(FIRST_RUN_S + 3600).await;
    assert_eq!(fixture.history()[0].outcome, OccurrenceOutcome::Created);
    assert!(fixture.jobs().is_empty());

    // Reschedule to run, edit the command to fail, and the next occurrence runs the edit.
    fixture.complete_all();
    let (status, saved) = send(&router, "PUT", &path, input("11:00", Some("run_command"))).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let mut stored = records(&settings).unwrap();
    stored[0].last_processed_date = Some("2026-03-08".into());
    settings.set(SETTING, json!(stored), Scope::Local).unwrap();
    fixture.set_commands(json!([
        {"id":"nightly","title":"Nightly check","kind":"shell","command":"exit 4"},
        {"id":"review","title":"Review","kind":"ai","prompt":"Review synthetic work"}
    ]));
    fixture.pass(FIRST_RUN_S + DAY_S + 3600).await;
    let last = fixture.history().pop().unwrap();
    assert_eq!(last.outcome, OccurrenceOutcome::DeliveryFailed);
    assert_eq!(fixture.jobs()[0].status, JobStatus::Failed);
}

/// A changed command kind that no longer suits the saved action waits, visibly.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_kind_change_under_an_ai_action_waits_for_a_new_save() {
    let fixture = Fixture::new();
    fixture.set_commands(shell("exit 0"));
    fixture.set_schedule(Some(ScheduleAction::NewAiSession));
    fixture.pass(FIRST_RUN_S).await;
    assert!(fixture.history().is_empty());
    assert!(fixture.tickets().is_empty());
    let router = crate::app(fixture.state.clone());
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/checkouts/{}/command-schedules", fixture.checkout))
                .header("x-hotsheet-secret", "synthetic-secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let listed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        listed[0]["unavailable"]
            .as_str()
            .unwrap()
            .contains("does not suit")
    );
    assert!(listed[0].get("effective_action").is_none());
}

/// A schedule saved before a host restart fires on the new host.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_pending_schedule_survives_a_server_restart() {
    let mut fixture = Fixture::new();
    fixture.set_commands(shell("exit 0"));
    fixture.set_schedule(None);
    // Before the occurrence: nothing to do yet.
    fixture.pass(FIRST_RUN_S - 2 * 3600).await;
    assert!(fixture.history().is_empty());
    fixture.restart();
    reconcile(&fixture.state, &fixture.checkout).unwrap();
    fixture.pass(FIRST_RUN_S).await;
    let item = fixture.history().remove(0);
    assert_eq!(item.outcome, OccurrenceOutcome::Delivered);
    assert_eq!(item.turn_completed, Some(true));
    assert_eq!(fixture.tickets()[0].status, Status::Completed);
}

/// A run the host lost before its Job existed is uncertain on restart: the claim is
/// released, a note explains it, and it never reruns; its open ticket blocks the schedule.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_interrupted_run_is_uncertain_and_never_reruns() {
    let mut fixture = Fixture::new();
    fixture.set_commands(shell("exit 0"));
    fixture.set_schedule(None);
    process_checkout(
        &fixture.state,
        &fixture.checkout,
        Timestamp::from_second(FIRST_RUN_S).unwrap(),
    )
    .unwrap();
    // The host fenced and claimed, then died before starting the Job.
    let ticket = fixture.tickets().remove(0);
    let now = crate::now();
    ops::claim(
        &fixture.store,
        &ticket.id,
        &now,
        now.plus_minutes(30),
        &worker_of(&ticket),
        None,
    )
    .unwrap();
    let settings = fixture.settings();
    let mut stored = records(&settings).unwrap();
    stored[0].history[0].outcome = OccurrenceOutcome::DeliveryDispatching;
    settings.set(SETTING, json!(stored), Scope::Local).unwrap();

    fixture.restart();
    reconcile(&fixture.state, &fixture.checkout).unwrap();
    // A second recovery pass changes nothing.
    reconcile(&fixture.state, &fixture.checkout).unwrap();
    let item = fixture.history().remove(0);
    assert_eq!(item.outcome, OccurrenceOutcome::DeliveryUncertain);
    assert_eq!(
        item.delivery_failure.as_ref().map(|failure| failure.stage),
        Some(CommandDeliveryStage::Uncertain)
    );
    let ticket = fixture.tickets().remove(0);
    assert_eq!(ticket.claimed_by, None);
    assert_eq!(
        ticket
            .notes
            .iter()
            .filter(|note| note.summary.as_deref()
                == Some("Scheduled command needs reconciliation"))
            .count(),
        1
    );
    fixture.pass(FIRST_RUN_S + DAY_S).await;
    assert!(fixture.jobs().is_empty(), "an uncertain run never reruns");
    assert_eq!(
        fixture.history()[1].outcome,
        OccurrenceOutcome::SkippedOpenTicket
    );
}

/// A Job that finished while the host lost its settle write is settled from the Job record
/// on restart: success still completes the ticket.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_8j7zrf_restart_settles_a_finished_job_from_its_record() {
    let mut fixture = Fixture::new();
    fixture.set_commands(shell("exit 0"));
    fixture.set_schedule(None);
    fixture.pass(FIRST_RUN_S).await;
    // Roll the settle back as if the host died right after the Job finished.
    let ticket = fixture.tickets().remove(0);
    ops::update(
        &fixture.store,
        &ticket.id,
        crate::now(),
        ops::TicketPatch {
            status: Some(Status::Started),
            ..Default::default()
        },
    )
    .unwrap();
    let now = crate::now();
    ops::claim(
        &fixture.store,
        &ticket.id,
        &now,
        now.plus_minutes(30),
        &worker_of(&ticket),
        None,
    )
    .unwrap();
    let settings = fixture.settings();
    let mut stored = records(&settings).unwrap();
    stored[0].history[0].turn_completed = Some(false);
    settings.set(SETTING, json!(stored), Scope::Local).unwrap();

    fixture.restart();
    reconcile(&fixture.state, &fixture.checkout).unwrap();
    let item = fixture.history().remove(0);
    assert_eq!(item.outcome, OccurrenceOutcome::Delivered);
    assert_eq!(item.turn_completed, Some(true));
    let ticket = fixture.tickets().remove(0);
    assert_eq!(ticket.status, Status::Completed);
    assert_eq!(ticket.claimed_by, None);
    assert_eq!(fixture.jobs().len(), 1, "recovery never reruns the command");
}

#[test]
fn hs2_8j7zrf_failure_reasons_name_each_unsuccessful_job_status() {
    assert_eq!(failure_reason(None), Some("command_lost"));
    assert_eq!(
        retry_after(None, true, 0),
        DeliveryRetry {
            failure_count: 1,
            retry_after_ms: Some(60_000)
        }
    );
    assert_eq!(
        retry_after(Some(retry_after(None, true, 0)), true, 0).retry_after_ms,
        Some(300_000)
    );
    let third = retry_after(
        Some(DeliveryRetry {
            failure_count: 2,
            retry_after_ms: None,
        }),
        true,
        0,
    );
    assert_eq!(third.retry_after_ms, None);
    assert_eq!(retry_after(None, false, 0).retry_after_ms, None);
    assert!(worker_id("01ABC").ends_with("-01abc"));
}
