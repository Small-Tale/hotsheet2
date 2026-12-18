//! HS2-4J6V46: authenticated adapters over the one shared target runtime.
use crate::{AppState, api_error::ApiError};
use axum::{
    Json,
    extract::{OriginalUri, State},
    http::{Method, StatusCode},
};
use hotsheet_orchestration::{
    Backoff, BranchFollowState, ExternalProviders, GateFollowState, HostedExternalOperation,
    LiveExternalProviders, MAX_BRANCH_WAIT_MS, MAX_SCHEDULER_WAIT_MS, MAX_TARGET_EVENT_WAIT_MS,
    OrchestrationRuntime, SchedulerFollowState, TargetEventPage, TargetEvents, TargetSessionEvent,
    TargetTicketEvent, WatchState, best_effort, error_status, is_fast_step,
    record_best_effort_failure, request_cleanup_now,
};
use hotsheet_sync::{LockExt, atomic::saturating_increment_relaxed};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::orchestration::{OrchestrationError, valid_identifier};
use hotsheet_ticketing::{
    ProviderConfigRegistry, ProviderConnection, ProviderError, TicketProvider,
};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

static FOLLOWER_EXIT_FAILURES: AtomicU64 = AtomicU64::new(0);

/// The shared runtime with this server as its capacity probe (HS2-J8PRTV) and its
/// terminal host (HS2-GDJXGZ): sessions live here, so only this process can say what
/// is running or start another. The scheduler's executor (HS2-95SWQ4) is the one
/// `OrchestrationRuntime::live` attaches: the sessions this runtime owns. Call on a
/// blocking thread.
/// HS2-2DPGDY: the runtime as this server composes it, for its own event hooks.
pub(crate) fn server_runtime(
    state: &AppState,
    handle: tokio::runtime::Handle,
) -> Result<Arc<OrchestrationRuntime>, OrchestrationError> {
    runtime(state, handle)
}

struct ServerExternalProviders {
    state: AppState,
    native: LiveExternalProviders,
}

impl ExternalProviders for ServerExternalProviders {
    fn open(
        &self,
        config: &ProviderConfigRegistry,
        connection: &ProviderConnection,
    ) -> Result<Arc<dyn TicketProvider>, ProviderError> {
        self.native.open(config, connection)
    }

    fn open_operation(
        &self,
        config: &ProviderConfigRegistry,
        connection: &ProviderConnection,
        operation: HostedExternalOperation,
    ) -> Result<Arc<dyn TicketProvider>, ProviderError> {
        super::providers::open_hosted_provider(&self.state, config, connection, operation)
    }
}

pub(super) fn runtime(
    state: &AppState,
    handle: tokio::runtime::Handle,
) -> Result<Arc<OrchestrationRuntime>, OrchestrationError> {
    let probe = Arc::new(crate::host_health::capacity::ServerCapacity {
        state: state.clone(),
        runtime: handle.clone(),
    });
    let sessions = Arc::new(crate::routes::orchestration_sessions::ServerSessions {
        state: state.clone(),
        runtime: handle,
    });
    // HS2-XHQ1EH: waiting permission requests are shown in this server's bridge.
    let prompt = Arc::new(crate::routes::orchestration_permissions::BridgePrompt {
        state: state.clone(),
    });
    // HS2-EX594V: home-outage notifications go to this server's inbox.
    let notices = Arc::new(crate::notifications::ServerHomeNotices {
        state: state.clone(),
    });
    if let Some(runtime) = &state.orchestration_runtime {
        // HS2-95SWQ4: an injected runtime keeps the executor it was given.
        return Ok(Arc::new(
            OrchestrationRuntime::clone(runtime)
                .with_tasks(state.orchestration_tasks().threads().clone())
                .with_capacity_probe(probe)
                .with_session_host(sessions)
                .with_permission_prompt(prompt)
                .with_home_notices(notices),
        ));
    }
    OrchestrationRuntime::live(
        state.machine_home(),
        state.checkout_registry.clone(),
        state.provider_config(),
    )
    .map(|runtime| {
        let runtime = runtime
            // HS2-H1CSSN: its threads are this server's, stopped when it stops.
            .with_tasks(state.orchestration_tasks().threads().clone())
            .with_external_providers(Arc::new(ServerExternalProviders {
                state: state.clone(),
                native: LiveExternalProviders::new(state.machine_home()),
            }))
            .with_target_events(target_events(state))
            .with_capacity_probe(probe)
            .with_session_host(sessions)
            .with_permission_prompt(prompt)
            .with_home_notices(notices);
        match test_gate_relink_retry() {
            Some(first) => runtime.with_gate_relink_retry(first),
            None => runtime,
        }
    })
    .map(Arc::new)
}

/// HS2-A7YCB2: the environment switch a real-server browser test sets so the gate
/// follower's re-links of an ended CI watch (30 seconds, then 60, then 120) come in
/// milliseconds, and a gate reaches `watch_gone` within the test. Honored only by a
/// build with the test permission vault
/// (`hotsheet_aitools::test_permission_vault_available`), never by a shipped server.
pub const GATE_RELINK_RETRY_MS_ENV: &str = "HOTSHEET_TEST_GATE_RELINK_RETRY_MS";

fn test_gate_relink_retry() -> Option<std::time::Duration> {
    static FIRST: std::sync::OnceLock<Option<std::time::Duration>> = std::sync::OnceLock::new();
    *FIRST.get_or_init(|| {
        if !hotsheet_aitools::test_permission_vault_available() {
            return None;
        }
        std::env::var(GATE_RELINK_RETRY_MS_ENV)
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|ms| *ms > 0)
            .map(std::time::Duration::from_millis)
    })
}

/// HS2-7QHWHJ: this server's ticket changes as a cursor feed for orchestration
/// projects that follow one of its checkouts.
pub(crate) fn target_events(state: &AppState) -> Arc<dyn TargetEvents> {
    Arc::new(ServerEvents(state.clone()))
}

struct ServerEvents(AppState);

/// Watch the linked Git stores of `checkout` that this server does not host.
fn follow_unhosted_stores(state: &AppState, checkout: &hotsheet_ticketing::checkouts::Checkout) {
    let hosted = state.host.locations();
    let is_hosted = |connection_id: &str, root: &std::path::Path| {
        hosted.iter().any(|(id, hosted_root)| {
            id == connection_id
                || hotsheet_sync::paths::canonicalize(hosted_root)
                    .is_ok_and(|hosted_root| hosted_root == root)
        })
    };
    let mut unhosted = Vec::new();
    for source in checkout
        .sources
        .iter()
        .filter(|source| source.is_native_store())
    {
        let root = std::path::PathBuf::from(&source.locator);
        if is_hosted(&source.connection_id, &root) {
            // Hosted now: its own store watcher reports it.
            state.target_store_watches.forget(&source.connection_id);
        } else {
            unhosted.push(crate::target_store_watch::UnhostedStore {
                connection_id: source.connection_id.clone(),
                root,
            });
        }
    }
    state
        .target_store_watches
        .follow(unhosted, &state.event_log, &state.events);
}

impl TargetEvents for ServerEvents {
    fn poll(
        &self,
        checkout: &hotsheet_ticketing::checkouts::Checkout,
        since: Option<u64>,
        wait_ms: u64,
    ) -> Result<TargetEventPage, OrchestrationError> {
        let state = &self.0;
        // HS2-04WW8B: a stopping server reports nothing more. Its own followers end, and
        // a follower elsewhere keeps its cursor and catches up with the next server.
        let stopping = || {
            OrchestrationError::TargetOperation(
                hotsheet_ticketing::orchestration::TargetOpError::Failed,
            )
        };
        if state.is_stopping() {
            return Err(stopping());
        }
        // Ticket changes are published under the git connection id of their store.
        let sources: std::collections::HashSet<&str> = checkout
            .sources
            .iter()
            .filter(|source| source.is_native_store())
            .map(|source| source.connection_id.as_str())
            .collect();
        // HS2-YC2P7K: a claim or a release is a ticket change a run follows: it is
        // how a dispatcher-mode run learns which worker took its ticket.
        let ticket_change = |event: &crate::ChangeEvent| {
            matches!(
                event.kind.as_str(),
                "created"
                    | "updated"
                    | "deleted"
                    | "changed"
                    | "claimed"
                    | "released"
                    | "moved"
                    | crate::target_store_watch::TARGET_STORE_CHANGE_KIND
            ) && sources.contains(event.store.as_str())
        };
        // HS2-G5FYP6: a linked Git store this server does not host has no store watcher;
        // keep a light watch on its tickets while followers ask, so a write made there
        // outside the server (a headless CLI) reaches the feed too.
        follow_unhosted_stores(state, checkout);
        // A headless follower needs the same project-settings events as an open UI.
        if std::path::Path::new(&checkout.root).join(".git").exists() {
            state.watch_checkout_repository(checkout);
        }
        // HS2-XA9DZA: a push from this checkout moves its remote-tracking refs; keep a
        // watch on them while followers ask, so a site's late handoff push wakes its home.
        state.code_ref_watches.follow(
            &checkout.id,
            std::path::Path::new(&checkout.root),
            &state.event_log,
            &state.events,
        );
        let refs_change = |event: &crate::ChangeEvent| {
            event.kind == crate::code_ref_watch::CODE_REFS_CHANGE_KIND && event.store == checkout.id
        };
        // HS2-ESVYQH: the checkout's coordination pool changed (a review return).
        let pool_change = |event: &crate::ChangeEvent| {
            event.kind == crate::code_ref_watch::POOL_CHANGE_KIND && event.store == checkout.id
        };
        // HS2-2CR7H3/HS2-QY5YRN: the milestone registry or project time zone changed.
        let milestones_change = |event: &crate::ChangeEvent| {
            event.kind == crate::watcher::MILESTONES_CHANGE_KIND && event.store == checkout.id
        };
        // HS2-257Q2Z: a session an orchestrator started in this checkout ended or
        // finished a turn.
        let session_change = |event: &crate::ChangeEvent| {
            event.kind == crate::routes::orchestration_sessions::SESSION_CHANGE_KIND
                && event.store == checkout.id
        };
        let mut page = TargetEventPage {
            cursor: 0,
            events: Vec::new(),
            sessions: Vec::new(),
            overflow: false,
            // HS2-FJ6MDW: filled by the shared runtime after the wait.
            speculation: None,
            remote_refs_changed: false,
            handoffs: Vec::new(),
            pool_changed: false,
            milestones_changed: false,
        };
        // Whether the event was one this checkout's followers want.
        let take = |page: &mut TargetEventPage, event: &crate::ChangeEvent| {
            let Some(cursor) = event.cursor else {
                return false;
            };
            if ticket_change(event) {
                page.events.push(TargetTicketEvent {
                    cursor,
                    connection_id: event.store.clone(),
                    native_id: event.id.clone(),
                });
            } else if session_change(event) {
                page.sessions.push(TargetSessionEvent {
                    cursor,
                    session_id: event.id.clone(),
                });
            } else if refs_change(event) {
                page.remote_refs_changed = true;
            } else if event.kind == crate::github_webhooks::HANDOFF_PUSH_KIND
                && event.store == checkout.id
                && let Some((connection_id, native_id)) = event.id.split_once(':')
                && sources.contains(connection_id)
            {
                page.handoffs.push(TargetTicketEvent {
                    cursor,
                    connection_id: connection_id.to_owned(),
                    native_id: native_id.to_owned(),
                });
            } else if pool_change(event) {
                page.pool_changed = true;
            } else if milestones_change(event) {
                page.milestones_changed = true;
            } else {
                return false;
            }
            true
        };
        let Some(since) = since else {
            page.cursor = state.event_cursor();
            return Ok(page);
        };
        // Subscribe before reading the log, so a change in between is not missed.
        let mut receiver = state.events.subscribe();
        let (backlog, overflow, mut cursor) = state.event_log.with_lock(|log| {
            let (events, overflow) = log.since(since);
            (events, overflow, log.seq)
        });
        page.overflow = overflow;
        let mut found = false;
        for event in &backlog {
            found |= take(&mut page, event);
        }
        if !found && !page.overflow && wait_ms > 0 {
            // Wait for the next change of this checkout, woken by the stream itself.
            let Ok(handle) = tokio::runtime::Handle::try_current() else {
                page.cursor = cursor;
                return Ok(page);
            };
            let waited = handle.block_on(async {
                let next = tokio::time::timeout(std::time::Duration::from_millis(wait_ms), async {
                    loop {
                        match receiver.recv().await {
                            Ok(event) if event.cursor.is_some_and(|at| at <= cursor) => {}
                            Ok(event) => {
                                if let Some(at) = event.cursor {
                                    cursor = cursor.max(at);
                                }
                                if take(&mut page, &event) {
                                    return Some(Ok(()));
                                }
                            }
                            // The receiver fell behind: the caller must catch up fully.
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                return Some(Err(()));
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                        }
                    }
                });
                tokio::select! {
                    waited = next => Some(waited),
                    () = state.stopping() => None,
                }
            });
            let Some(waited) = waited else {
                return Err(stopping());
            };
            match waited {
                Ok(Some(Ok(()))) => {}
                Ok(Some(Err(()))) => {
                    page.overflow = true;
                    cursor = state.event_cursor();
                }
                Ok(None) | Err(_) => {}
            }
        }
        let last = page
            .events
            .iter()
            .map(|event| event.cursor)
            .chain(page.sessions.iter().map(|event| event.cursor))
            .chain(page.handoffs.iter().map(|event| event.cursor))
            .max();
        page.cursor = last.map_or(cursor, |last| last.max(cursor));
        Ok(page)
    }
}

/// Start a follower for every target of this owner that has an unfinished run, or an
/// unfinished session (HS2-257Q2Z), a planned ticket (HS2-TMA4YA), or, while the
/// default goal is re-planned automatically, every project target (HS2-BQN0M5), and
/// no follower yet. A follower holds one bounded
/// request open on its target, syncs the runs whose tickets changed, wakes the owner's
/// scheduler for a session change no run event reports, backs off after a failure, and
/// ends when the target has neither. With none, nothing is started and no target is
/// contacted.
fn ensure_watchers(state: &AppState, owner: &str) {
    let Some(shared) = best_effort(
        "target_watchers_runtime",
        Some(owner),
        None,
        runtime(state, tokio::runtime::Handle::current()),
    ) else {
        return;
    };
    let runs: Vec<_> = best_effort(
        "target_watchers_run_list",
        Some(owner),
        None,
        shared.run_list(owner, false),
    )
    .unwrap_or_default()
    .into_iter()
    .filter(|run| !run.state.is_terminal())
    .collect();
    let mut targets: std::collections::BTreeSet<String> = shared
        .site_handoff_watch_homes(owner, &runs)
        .into_iter()
        .chain(runs.into_iter().map(|run| run.target.target_id))
        .collect();
    targets.extend(
        best_effort(
            "target_watchers_session_list",
            Some(owner),
            None,
            shared.session_list(owner, true),
        )
        .unwrap_or_default()
        .into_iter()
        .map(|session| session.target_id),
    );
    // HS2-TMA4YA: a target whose tickets an unfinished plan step names, with or without
    // a run on them.
    targets.extend(shared.planned_targets(owner));
    // HS2-BQN0M5: every project target while a new ticket there re-plans the default
    // goal automatically.
    targets.extend(shared.replan_targets(owner));
    // HS2-KXKA7X: every project a `ticket_opened` trigger that fires watches.
    targets.extend(shared.trigger_targets(owner));
    for target in targets {
        // Followers of targets, one per `(machine home, owner, target)` of this server
        // (HS2-KM9CTG), kept by its orchestration tasks (HS2-H1CSSN).
        let key = format!("{}|{target}|watch", loop_key(state, owner));
        if !state.orchestration_tasks().begin_loop(&key) {
            continue;
        }
        let (task_key, state, owner) = (key.clone(), state.clone(), owner.to_owned());
        let tasks = state.orchestration_tasks().clone();
        tasks.spawn_keyed_loop(&key, async move {
            let mut watch = WatchState::default();
            let mut backoff = Backoff::default();
            // HS2-KM9CTG: a stopping server follows nothing more.
            while !state.is_stopping() {
                let (task_state, task_owner, task_target) =
                    (state.clone(), owner.clone(), target.clone());
                let step = move || {
                    let step =
                        runtime(&task_state, tokio::runtime::Handle::current()).map(|runtime| {
                            runtime.watch_step_now(
                                &task_owner,
                                &task_target,
                                &mut watch,
                                MAX_TARGET_EVENT_WAIT_MS,
                            )
                        });
                    step.map(|step| (step, watch))
                };
                // On stop, keep any running step owned while discarding its result.
                let Some((step, returned)) =
                    await_follower_step(&state, "target_watch", &owner, step).await
                else {
                    break;
                };
                watch = returned;
                if !step.active {
                    break;
                }
                // Bounded backoff; the watch keeps its cursor, so nothing is missed.
                if let Some(delay) = backoff.after_step(step.failed)
                    && !pause(&state, delay).await
                {
                    break;
                }
            }
            state.orchestration_tasks().end_loop(&task_key);
        });
    }
}

/// HS2-H1CSSN: `work`, unless the server starts stopping first.
async fn until_stopping<T>(
    state: &AppState,
    work: impl std::future::Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        done = work => Some(done),
        () = state.stopping() => None,
    }
}

/// HS2-536K1P: a blocking orchestration step that panicked or was cancelled is reported,
/// not dropped. Its own failures are recorded by the step itself.
fn log_join_failure<T>(joined: Result<T, tokio::task::JoinError>) {
    if let Err(error) = joined {
        tracing::warn!(%error, "orchestration blocking step did not finish");
    }
}

/// HS2-536K1P: a follower thread that could not start is reported. A refusal while the
/// server is stopping is expected and stays quiet.
fn log_spawn_failure(state: &AppState, task: &'static str, spawned: std::io::Result<()>) {
    if let Err(error) = spawned
        && !state.is_stopping()
    {
        tracing::warn!(task, %error, "orchestration follower thread did not start");
    }
}

/// Cancel a queued step on stop. A running blocking step cannot be interrupted,
/// so keep it in its tracked outer loop until it ends, without using its result.
pub(super) async fn blocking_step<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<Result<T, tokio::task::JoinError>> {
    if state.is_stopping() {
        return None;
    }
    let worker_state = state.clone();
    let mut handle = tokio::task::spawn_blocking(move || (!worker_state.is_stopping()).then(work));
    let outcome = tokio::select! {
        biased;
        () = state.stopping() => {
            handle.abort();
            let _ = handle.await; // the abort makes a cancelled join the expected outcome
            return None;
        }
        done = &mut handle => done,
    };
    outcome.transpose()
}

/// Distinguish an unexpected follower exit from an orderly stop. The caller
/// releases the loop key after either outcome.
async fn await_follower_step<T>(
    state: &AppState,
    operation: &'static str,
    owner: &str,
    work: impl FnOnce() -> Result<T, OrchestrationError> + Send + 'static,
) -> Option<T>
where
    T: Send + 'static,
{
    let code = match blocking_step(state, work).await? {
        Ok(Ok(result)) => return Some(result),
        Ok(Err(_)) => "runtime_unavailable",
        Err(_) => "blocking_task_join_failed",
    };
    if !state.is_stopping() {
        let failure_count = saturating_increment_relaxed(&FOLLOWER_EXIT_FAILURES);
        let checkout_id = if valid_identifier(owner).is_ok() {
            owner
        } else {
            ""
        };
        tracing::warn!(
            operation = %operation,
            checkout_id = %checkout_id,
            code = %code,
            failure_count,
            "orchestration follower exited"
        );
    }
    None
}

/// HS2-H1CSSN: a follower's backoff delay, cut short by a stop. Whether it may go on.
async fn pause(state: &AppState, delay: std::time::Duration) -> bool {
    until_stopping(state, tokio::time::sleep(delay))
        .await
        .is_some()
}

/// HS2-KM9CTG: the registry key of one server's background task for an owner. It
/// names the server instance as well as the machine home, so a server started after
/// another over the same home in one process runs its own tasks, while each of them
/// ends at its next step once its own server is stopping.
pub(super) fn loop_key(state: &AppState, owner: &str) -> String {
    format!(
        "{}|{:p}|{owner}",
        state.machine_home().display(),
        Arc::as_ptr(&state.lifecycle)
    )
}

/// HS2-5JBYPV: follow the owner's gates that still wait on a provider. The follower
/// holds one bounded wait open on the provider adapter's own records (for GitHub
/// Actions, the watch Job store), records each change as a run event, and ends when no
/// gate waits any more. With no such gate nothing is started.
fn ensure_gate_follower(state: &AppState, owner: &str) {
    // Gate followers, one per `(machine home, owner)` of this server (HS2-KM9CTG).
    let key = format!("{}|gates", loop_key(state, owner));
    if !state.orchestration_tasks().begin_or_request_loop(&key) {
        return;
    }
    let (task_key, state, owner) = (key.clone(), state.clone(), owner.to_owned());
    let tasks = state.orchestration_tasks().clone();
    tasks.spawn_keyed_loop(&key, async move {
        let key = task_key;
        let mut follow = GateFollowState::default();
        let mut backoff = Backoff::default();
        // HS2-KM9CTG: a stopping server follows nothing more.
        while !state.is_stopping() {
            state.orchestration_tasks().begin_loop_step(&key);
            let (task_state, task_owner) = (state.clone(), owner.clone());
            let started = std::time::Instant::now();
            let step = move || {
                let step = runtime(&task_state, tokio::runtime::Handle::current()).map(|runtime| {
                    runtime.gate_follow_step_now(&task_owner, &mut follow, MAX_TARGET_EVENT_WAIT_MS)
                });
                step.map(|step| (step, follow))
            };
            let Some((step, returned)) =
                await_follower_step(&state, "gate_follow", &owner, step).await
            else {
                break;
            };
            follow = returned;
            if !step.active {
                // HS2-7EA0BZ: an ensure after this step's empty snapshot must not
                // disappear with the old owner. Retire atomically or read again.
                if state.orchestration_tasks().end_loop_if_unrequested(&key) {
                    return;
                }
                continue;
            }
            // A step that neither waited nor learned anything (a denied gate, an
            // adapter that cannot wait) backs off instead of spinning.
            let idle = step.changed.is_empty() && is_fast_step(started.elapsed());
            if let Some(delay) = backoff.after_step(idle)
                && !pause(&state, delay).await
            {
                break;
            }
        }
        state.orchestration_tasks().end_loop(&key);
    });
}

/// HS2-KXKA7X: follow the branch of every trigger of the owner that watches a branch's
/// CI or the commits landing on it, one loop per trigger. Each step holds one bounded
/// long poll open on the CI watch where the project lives (here, or over the reviewed
/// transport), delivers what it learned, and backs off after a failure or a step that
/// neither waited nor learned anything. A loop ends when its trigger stops firing.
pub(crate) fn ensure_branch_watchers(state: &AppState, owner: &str) {
    let Some(shared) = best_effort(
        "branch_watchers_runtime",
        Some(owner),
        None,
        runtime(state, tokio::runtime::Handle::current()),
    ) else {
        return;
    };
    for trigger in shared.branch_triggers(owner) {
        let key = format!("{}|{trigger}|branch", loop_key(state, owner));
        if !state.orchestration_tasks().begin_loop(&key) {
            continue;
        }
        let (task_key, state, owner) = (key.clone(), state.clone(), owner.to_owned());
        let tasks = state.orchestration_tasks().clone();
        tasks.spawn_keyed_loop(&key, async move {
            let mut follow = BranchFollowState::default();
            let mut backoff = Backoff::default();
            while !state.is_stopping() {
                let (task_state, task_owner, task_trigger) =
                    (state.clone(), owner.clone(), trigger.clone());
                let started = std::time::Instant::now();
                let step = move || {
                    let step =
                        runtime(&task_state, tokio::runtime::Handle::current()).map(|runtime| {
                            runtime.trigger_branch_step_now(
                                &task_owner,
                                &task_trigger,
                                &mut follow,
                                MAX_BRANCH_WAIT_MS,
                            )
                        });
                    step.map(|step| (step, follow))
                };
                let Some((step, returned)) =
                    await_follower_step(&state, "branch_watch", &owner, step).await
                else {
                    break;
                };
                follow = returned;
                if !step.active {
                    break;
                }
                if !step.deliveries.is_empty() {
                    note_orchestration_change(&state, &owner);
                }
                let idle = step.deliveries.is_empty() && is_fast_step(started.elapsed());
                if let Some(delay) = backoff.after_step(step.failed || idle)
                    && !pause(&state, delay).await
                {
                    break;
                }
            }
            state.orchestration_tasks().end_loop(&task_key);
        });
    }
    // HS2-W8S3TV: a `commit_landed` trigger also follows its branch's head where the
    // project lives, so a branch without CI lands commits too. Each step holds one
    // bounded long poll open on the hosted head; the loop backs off after a failure or
    // a step that neither waited nor learned anything (a host that cannot wait).
    for trigger in shared.head_triggers(owner) {
        let key = format!("{}|{trigger}|head", loop_key(state, owner));
        if !state.orchestration_tasks().begin_loop(&key) {
            continue;
        }
        let (task_key, state, owner) = (key.clone(), state.clone(), owner.to_owned());
        let tasks = state.orchestration_tasks().clone();
        tasks.spawn_keyed_loop(&key, async move {
            let mut backoff = Backoff::default();
            while !state.is_stopping() {
                let (task_state, task_owner, task_trigger) =
                    (state.clone(), owner.clone(), trigger.clone());
                let started = std::time::Instant::now();
                let step = move || {
                    runtime(&task_state, tokio::runtime::Handle::current()).map(|runtime| {
                        runtime.trigger_head_step_now(
                            &task_owner,
                            &task_trigger,
                            MAX_BRANCH_WAIT_MS,
                        )
                    })
                };
                let Some(step) = await_follower_step(&state, "head_watch", &owner, step).await
                else {
                    break;
                };
                if !step.active {
                    break;
                }
                if !step.deliveries.is_empty() {
                    note_orchestration_change(&state, &owner);
                }
                let idle = step.deliveries.is_empty() && is_fast_step(started.elapsed());
                if let Some(delay) = backoff.after_step(step.failed || idle)
                    && !pause(&state, delay).await
                {
                    break;
                }
            }
            state.orchestration_tasks().end_loop(&task_key);
        });
    }
}

/// HS2-KXKA7X: a request that changed the owner's triggers: clients read them again,
/// and the target followers and branch watches they need start.
fn triggered_owner(method: &Method, path: &str) -> Option<String> {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        (
            "POST",
            [
                "checkouts",
                owner,
                "orchestration",
                "triggers",
                "set" | "remove" | "on" | "dry_run" | "pause" | "resume" | "fire" | "pass",
            ],
        ) => Some((*owner).to_owned()),
        _ => None,
    }
}

/// HS2-ECWG50: run the owner's scheduling loop while its policy enables automatic
/// placement. Each step waits on the owner's run event stream and the scheduler's
/// wake marker, runs one pass when something changed, and ends when the policy no
/// longer enables it. A policy without automatic placement ends the task at its first
/// step, having started nothing and contacted no target. Call inside the runtime.
fn ensure_scheduler(state: &AppState, owner: &str) {
    // Scheduling loops, one per `(machine home, owner)` of this server (HS2-KM9CTG).
    let key = format!("{}|scheduler", loop_key(state, owner));
    if !state.orchestration_tasks().begin_loop(&key) {
        return;
    }
    let (task_key, state, owner) = (key.clone(), state.clone(), owner.to_owned());
    let tasks = state.orchestration_tasks().clone();
    tasks.spawn_keyed_loop(&key, async move {
        let key = task_key;
        let mut follow = SchedulerFollowState::default();
        let mut backoff = Backoff::default();
        // HS2-KM9CTG: a stopping server places nothing more.
        while !state.is_stopping() {
            let (task_state, task_owner) = (state.clone(), owner.clone());
            let started = std::time::Instant::now();
            let step = move || {
                let step = runtime(&task_state, tokio::runtime::Handle::current()).map(|runtime| {
                    runtime.scheduler_follow_step_now(
                        &task_owner,
                        &mut follow,
                        MAX_SCHEDULER_WAIT_MS,
                    )
                });
                (step, follow)
            };
            let Some(Ok((Ok(step), returned))) = blocking_step(&state, step).await else {
                break;
            };
            follow = returned;
            // HS2-YC2P7K: a pass may have dispatched runs. Their target is followed
            // like any other unfinished run's, so a claim or a completion there is
            // learned from the target's change feed.
            if step.trigger.is_some() {
                // HS2-W27N1D: a pass may have started or wound down sessions; clients
                // showing this owner's orchestration read it again.
                if !step.failed {
                    note_orchestration_change(&state, &owner);
                }
                let (task_state, task_owner) = (state.clone(), owner.clone());
                let joined = blocking_step(&state, move || {
                    ensure_watchers_blocking(&task_state, &task_owner)
                })
                .await;
                if let Some(joined) = joined {
                    log_join_failure(joined);
                }
            }
            if !step.active {
                break;
            }
            // A failed pass, or a step that neither waited nor planned, backs off
            // instead of spinning. The follower keeps its cursor, so nothing is missed.
            let idle = step.trigger.is_none() && is_fast_step(started.elapsed());
            if let Some(delay) = backoff.after_step(step.failed || idle)
                && !pause(&state, delay).await
            {
                break;
            }
        }
        state.orchestration_tasks().end_loop(&key);
    });
}

/// The owning checkout of a request that may have turned automatic placement on, or
/// that asks the scheduler something: its loop is started when the policy enables it.
fn scheduled_owner(method: &Method, path: &str) -> Option<String> {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        // HS2-J3ZF27: a switch back to Orchestration resumes a kept automatic policy.
        (
            "PUT",
            [
                "checkouts",
                owner,
                "orchestration",
                "policy" | "project-type",
            ],
        )
        // HS2-TZJYKH: Start/Pause and role sessions are policy edits too.
        | (
            "PUT",
            [
                "checkouts",
                owner,
                "orchestration",
                "policy",
                "automatic" | "role-sessions",
            ],
        )
        | ("POST", ["checkouts", owner, "orchestration", "scheduler", _]) => {
            Some((*owner).to_owned())
        }
        _ => None,
    }
}

impl AppState {
    /// HS2-WBREDM: at server start, follow every target that still has an unfinished
    /// run. A follower's first step reconciles each of those runs with its target, so
    /// nothing is resumed on a record that went stale while this server was down. With
    /// no unfinished run nothing is started and no target is contacted. Call once,
    /// after the runtime is up and this process is the serving instance.
    pub fn spawn_run_recovery(&self) {
        let state = self.clone();
        self.orchestration_tasks().spawn_loop(async move {
            log_join_failure(
                tokio::task::spawn_blocking(move || {
                    let Ok(handle) = tokio::runtime::Handle::try_current() else {
                        record_best_effort_failure(
                            "run_recovery_runtime",
                            None,
                            None,
                            "runtime_handle_unavailable",
                        );
                        return;
                    };
                    let Some(shared) =
                        best_effort("run_recovery_runtime", None, None, runtime(&state, handle))
                    else {
                        return;
                    };
                    let owners =
                        best_effort("run_recovery_owners", None, None, shared.run_owners())
                            .unwrap_or_default();
                    for owner in owners {
                        ensure_watchers_blocking(&state, &owner);
                    }
                    // HS2-VVHVF0: and every owner with a gate that still waits on a
                    // provider, whether or not its run is finished. The follower's first
                    // step makes sure the Job monitor observes the watch.
                    for owner in shared.gate_owners() {
                        ensure_watchers_blocking(&state, &owner);
                    }
                    // HS2-TMA4YA: and every owner whose plan names target tickets.
                    for owner in shared.plan_owners() {
                        ensure_watchers_blocking(&state, &owner);
                    }
                    // HS2-KXKA7X: and every owner with triggers (their ticket followers
                    // and branch watches).
                    for owner in shared.trigger_owners() {
                        ensure_watchers_blocking(&state, &owner);
                    }
                    // HS2-ECWG50: and the scheduling loop of every owner whose policy
                    // enables automatic placement. With none, nothing is started.
                    for owner in shared.scheduler_owners() {
                        ensure_scheduler_blocking(&state, &owner);
                        // HS2-04WW8B: and its targets while the default goal is re-planned
                        // automatically, so tickets created while this server was down are
                        // caught up at start-up, not at some later request.
                        if !shared.replan_targets(&owner).is_empty() {
                            ensure_watchers_blocking(&state, &owner);
                        }
                    }
                    // HS2-HTS89S: validation steps a previous host process left running
                    // are stopped.
                    shared.reap_orphaned_validations();
                    // HS2-XHQ1EH: permission requests still waiting show again.
                    shared.show_waiting_permissions(crate::routes::permissions::now_ms());
                })
                .await,
            );
        });
    }
}

/// The owning checkout of a path that should have its targets followed: a dispatch,
/// a gate link or deployment request, or someone waiting on the run event stream.
fn watched_owner(method: &Method, path: &str) -> Option<String> {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        ("POST", ["checkouts", owner, "orchestration", "runs"])
        | (
            "POST",
            [
                "checkouts",
                owner,
                "orchestration",
                "runs",
                _,
                "gates" | "deployments",
            ],
        )
        | ("GET", ["checkouts", owner, "orchestration", "run-events"])
        // HS2-J89JC7: a timeline reader waits on the same run events.
        | ("GET", ["checkouts", owner, "orchestration", "timeline"]) => Some((*owner).to_owned()),
        // HS2-TMA4YA: a defined or refreshed plan step's tickets are followed from then on.
        ("POST", ["checkouts", owner, "orchestration", "readiness", "define" | "refresh"]) => {
            Some((*owner).to_owned())
        }
        // HS2-WBREDM: a run that was resumed, handed off or corrected back to life, or
        // an explicit reconciliation, is followed from then on.
        ("POST", ["checkouts", owner, "orchestration", "run-reconcile"])
        | (
            "POST",
            [
                "checkouts",
                owner,
                "orchestration",
                "runs",
                _,
                "reconcile" | "resume" | "handoff" | "correct",
            ],
        ) => Some((*owner).to_owned()),
        _ => None,
    }
}
/// HS2-W27N1D: the change-event kind that tells clients an orchestration project's
/// settings changed: its type, its projects and bindings, its policy or its sessions.
/// `store` and `id` are the owning checkout. Identifiers only; a client reads again.
pub(crate) const ORCHESTRATION_CHANGE_KIND: &str = "orchestration_changed";

/// The owner of a request that changes what Settings → Orchestration shows. Reads,
/// including the reads sent as POST (capacity, admission, validate, dry run), are not.
fn changed_owner(method: &Method, path: &str) -> Option<String> {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let owner = match (method.as_str(), parts.as_slice()) {
        (
            "PUT",
            [
                "checkouts",
                owner,
                "orchestration",
                "project-type" | "policy" | "targets",
            ],
        )
        | (
            "PUT",
            [
                "checkouts",
                owner,
                "orchestration",
                "policy",
                "automatic" | "role-sessions",
            ],
        )
        | (
            "POST",
            [
                "checkouts",
                owner,
                "orchestration",
                "projects" | "hosted-projects" | "targets" | "sessions",
            ],
        )
        | (
            "DELETE",
            [
                "checkouts",
                owner,
                "orchestration",
                "projects" | "hosted-projects",
                _,
            ],
        )
        | ("PATCH" | "DELETE", ["checkouts", owner, "orchestration", "targets", _])
        | (
            "POST",
            [
                "checkouts",
                owner,
                "orchestration",
                "targets",
                _,
                "make-home",
            ],
        )
        | ("PUT" | "DELETE", ["checkouts", owner, "orchestration", "targets", _, "binding"])
        | ("POST", ["checkouts", owner, "orchestration", "session-sync"])
        | (
            "POST",
            [
                "checkouts",
                owner,
                "orchestration",
                "sessions",
                _,
                "stop" | "takeover" | "hand-back" | "sync",
            ],
        ) => owner,
        _ => return None,
    };
    Some((*owner).to_owned())
}

/// HS2-W27N1D: tell every client following the owner that its orchestration changed.
pub(crate) fn note_orchestration_change(state: &AppState, owner: &str) {
    state.emit(crate::ChangeEvent {
        live: None,
        cursor: None,
        store: owner.to_owned(),
        kind: ORCHESTRATION_CHANGE_KIND.into(),
        id: owner.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// The API error for a runtime refusal. HS2-XHQ1EH: a refusal a person can answer
/// carries the record to answer, `request_id` or `note_id`.
pub(crate) fn orchestration_error(error: OrchestrationError) -> ApiError {
    let api = ApiError::new(
        StatusCode::from_u16(error_status(&error)).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        error.to_string(),
    )
    .with_code(error.code());
    // HS2-061YTB: a refused dispatch names the step requirement its target misses.
    let api = match error.refusal_detail() {
        Some((field, value)) => api.with_field(field, value),
        None => api,
    };
    // HS2-8Z9VHH: a refused admission names its reason, limit and observed value.
    let api = match error
        .admission_refusal()
        .and_then(|refusal| serde_json::to_value(refusal).ok())
    {
        Some(admission) => api.with_detail("admission", admission),
        None => api,
    };
    match error.answer_reference() {
        Some((field, id)) => api.with_field(field, id),
        None => api,
    }
}
/// HS2-K8AJBK: the checkout a gate-verdict push names.
fn gate_verdicts_checkout(method: &Method, path: &str) -> Option<String> {
    if method != Method::PUT {
        return None;
    }
    match path
        .trim_matches('/')
        .split('/')
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["checkouts", checkout, "target-gate-verdicts"] => Some((*checkout).to_owned()),
        _ => None,
    }
}

async fn execute(
    state: AppState,
    method: Method,
    path: String,
    body: Value,
    requester: Option<String>,
) -> Result<Json<Value>, ApiError> {
    // HS2-7QHWHJ: a subscriber gets followers before it starts waiting.
    let watched = watched_owner(&method, &path);
    if let (Some(owner), "GET") = (&watched, method.as_str()) {
        let (state, owner) = (state.clone(), owner.clone());
        log_join_failure(
            tokio::task::spawn_blocking(move || ensure_watchers_blocking(&state, &owner)).await,
        );
    }
    let follow = watched.map(|owner| (state.clone(), owner));
    let scheduled = scheduled_owner(&method, &path).map(|owner| (state.clone(), owner));
    let changed = changed_owner(&method, &path).map(|owner| (state.clone(), owner));
    // HS2-SHHGC6: a reader of the owner's settings gets its files watched, so a change
    // a CLI process writes without this server is announced too.
    let settings = super::orchestration_settings_watch::settings_owner(&method, &path)
        .map(|owner| (state.clone(), owner));
    // HS2-2EKDSM: a change this server makes is in flight until it is recorded.
    if let Some((state, owner)) = &changed {
        super::orchestration_settings_watch::begin_change(state, owner);
    }
    let (state_for_triggers, method_for_triggers, path_for_triggers) =
        (state.clone(), method.clone(), path.clone());
    let verdicts_for = gate_verdicts_checkout(&method, &path);
    let result = execute_blocking(state, method, path, body, requester).await;
    // HS2-K8AJBK: a material change to another machine's gate verdicts rereads that
    // checkout's milestone risk; an identical renewal stays quiet.
    if let (Ok(Json(outcome)), Some(checkout)) = (&result, verdicts_for)
        && outcome.get("material").and_then(Value::as_bool) == Some(true)
    {
        state_for_triggers.emit_milestone_risk_changed(&checkout);
    }
    if let (Err(_), Some((state, owner))) = (&result, &changed) {
        super::orchestration_settings_watch::change_failed(state, owner);
    }
    if let (Ok(_), Some((state, owner))) = (&result, settings) {
        log_join_failure(
            tokio::task::spawn_blocking(move || {
                super::orchestration_settings_watch::ensure_settings_watcher(&state, &owner);
            })
            .await,
        );
    }
    if let (Ok(_), Some((state, owner))) = (&result, changed) {
        let (seen_state, seen_owner) = (state.clone(), owner.clone());
        log_join_failure(
            tokio::task::spawn_blocking(move || {
                super::orchestration_settings_watch::seen_after_change(&seen_state, &seen_owner);
            })
            .await,
        );
        note_orchestration_change(&state, &owner);
    }
    // HS2-KXKA7X: changed triggers are read again by clients and get their followers.
    // A trigger that asked for a permission changed too (its pending turn On).
    if let Some(owner) = triggered_owner(&method_for_triggers, &path_for_triggers) {
        note_orchestration_change(&state_for_triggers, &owner);
        let state = state_for_triggers.clone();
        log_join_failure(
            tokio::task::spawn_blocking(move || {
                ensure_watchers_blocking(&state, &owner);
            })
            .await,
        );
    }
    // HS2-ECWG50: a policy that now enables automatic placement gets its loop.
    if let (Ok(_), Some((state, owner))) = (&result, scheduled) {
        log_join_failure(
            tokio::task::spawn_blocking(move || ensure_scheduler_blocking(&state, &owner)).await,
        );
    }
    // A new run gets a follower once it exists.
    if let (Ok(_), Some((state, owner))) = (&result, follow) {
        log_join_failure(
            tokio::task::spawn_blocking(move || ensure_watchers_blocking(&state, &owner)).await,
        );
    }
    result
}

impl AppState {
    /// HS2-DX1PQB: tell clients when a person takes over, pauses or stops an
    /// orchestrator session hosted on this machine, whichever process recorded it (this
    /// server's hosted route or a headless CLI). One thread waits on the runtime's
    /// hosted-session signal with the platform file watcher and publishes
    /// `terminal_orchestrator`; every client then refetches its terminals. Idle, it
    /// publishes nothing and makes no request. It ends when the server stops. Call
    /// inside the runtime, once per serving process.
    pub fn spawn_hosted_session_follower(&self) {
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let watcher = self.clone();
        // HS2-TWSXK7: the baseline is read here, before the thread starts its runtime and
        // platform watcher, so a takeover recorded meanwhile is announced, not taken as
        // already seen.
        let directory = self
            .machine_home()
            .join(hotsheet_orchestration::HOSTED_SESSION_SIGNAL_DIRECTORY);
        let seen = hotsheet_orchestration::signal_token(&directory);
        let tasks = self.orchestration_tasks().threads().clone();
        // HS2-H1CSSN: kept by this server's orchestration tasks and joined at shutdown.
        let spawned = self.orchestration_tasks().threads().spawn(
            "orchestration-hosted-session-signal",
            move || {
                let Ok(mut waiter) = hotsheet_orchestration::SignalWaiter::since(&directory, seen)
                else {
                    return;
                };
                let _stop = tasks.on_stop(waiter.cancel_handle());
                while !watcher.is_stopping() {
                    let changed = {
                        let _idle = tasks.idle();
                        waiter.wait(FOLLOWER_RECHECK)
                    };
                    if changed && !watcher.is_stopping() {
                        announce_terminal_orchestrator(&watcher, "");
                    }
                }
            },
        );
        log_spawn_failure(self, "orchestration-hosted-session-signal", spawned);
    }
}

impl AppState {
    /// HS2-KB2Y51: push this machine's orchestration lines to the remote servers that
    /// host its targets. Each wake recomputes the lines from local records (a run
    /// event, a scheduler wake, or the one-second safety re-check) and sends only a
    /// change, a half-lifetime renewal or a backed-off retry; with no remote target
    /// bound it reads one small file per wake and sends nothing.
    pub fn spawn_target_line_push(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let state = self.clone();
        let tasks = self.orchestration_tasks().threads().clone();
        // HS2-H1CSSN: kept by this server's orchestration tasks and joined at shutdown.
        let spawned =
            self.orchestration_tasks()
                .threads()
                .spawn("orchestration-line-push", move || {
                    let Some(shared) = best_effort(
                        "target_line_push_runtime",
                        None,
                        None,
                        runtime(&state, handle),
                    ) else {
                        return;
                    };
                    let home = state.machine_home();
                    let journals = (
                        hotsheet_ticketing::orchestration::RunEventJournal::new(home, "line-push"),
                        hotsheet_ticketing::orchestration::DecisionJournal::new(home, "line-push"),
                    );
                    let wake = home.join(hotsheet_orchestration::SCHEDULER_WAKE_DIRECTORY);
                    let waiter = match &journals {
                        // HS2-6RQVFY: each pass reads first, so the stream starts in the
                        // background and the first pass is not held for its start.
                        (Ok(runs), Ok(decisions)) => hotsheet_jobs::ChangeWaiter::starting(&[
                            runs.directory(),
                            decisions.directory(),
                            wake.as_path(),
                        ])
                        .ok(),
                        _ => None,
                    };
                    let _stop = waiter
                        .as_ref()
                        .map(|waiter| tasks.on_stop(waiter.cancel_handle()));
                    let mut pushed = hotsheet_orchestration::LinePushState::default();
                    let mut remembered = false;
                    while !state.is_stopping() {
                        // Destinations pushed before stay in the pass until withdrawn.
                        if remembered || shared.has_remote_targets() {
                            remembered = shared
                                .push_target_lines_now(&mut pushed)
                                .is_ok_and(|report| !report.destinations.is_empty());
                        }
                        // HS2-56C66H: idle while it waits, so a stop can be measured from rest.
                        let _idle = tasks.idle();
                        match &waiter {
                            Some(waiter) => {
                                let _ = waiter.wait(FOLLOWER_RECHECK);
                            }
                            None => {
                                tasks.wait_stop(FOLLOWER_RECHECK);
                            }
                        }
                    }
                });
        log_spawn_failure(self, "orchestration-line-push", spawned);
    }
}

impl AppState {
    /// HS2-PNCA93: start an owner's scheduling loop when a process other than this
    /// server enables automatic placement, such as `hotsheet-cli orchestration policy
    /// set`. Every policy or project-type change writes this machine's scheduler wake
    /// marker; on each new marker this follower starts the loop of every owner whose
    /// policy now enables automatic placement and that has none running. A running loop
    /// sees the same marker itself and ends when its policy no longer enables it. Idle,
    /// it reads one small file at each safety re-check and makes no request. Call
    /// inside the runtime, once per serving process.
    pub fn spawn_scheduler_wake_follower(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let state = self.clone();
        let directory = self
            .machine_home()
            .join(hotsheet_orchestration::SCHEDULER_WAKE_DIRECTORY);
        let _ = std::fs::create_dir_all(&directory);
        let token = directory.join("token");
        // Read before the thread starts, so a change made meanwhile is not taken as seen.
        let mut seen = std::fs::read_to_string(&token).ok();
        let tasks = self.orchestration_tasks().threads().clone();
        // HS2-H1CSSN: kept by this server's orchestration tasks and joined at shutdown.
        let spawned =
            self.orchestration_tasks()
                .threads()
                .spawn("orchestration-scheduler-wake", move || {
                    let waiter = hotsheet_jobs::ChangeWaiter::starting(&[directory.as_path()]).ok();
                    let _stop = waiter
                        .as_ref()
                        .map(|waiter| tasks.on_stop(waiter.cancel_handle()));
                    while !state.is_stopping() {
                        // HS2-56C66H: idle while it waits, so a stop can be measured from rest.
                        {
                            let _idle = tasks.idle();
                            match &waiter {
                                Some(waiter) => {
                                    let _ = waiter.wait(FOLLOWER_RECHECK);
                                }
                                None => {
                                    tasks.wait_stop(FOLLOWER_RECHECK);
                                }
                            }
                        }
                        if state.is_stopping() {
                            break;
                        }
                        let current = std::fs::read_to_string(&token).ok();
                        if current == seen {
                            continue;
                        }
                        seen = current;
                        let Some(shared) = best_effort(
                            "scheduler_wake_runtime",
                            None,
                            None,
                            runtime(&state, handle.clone()),
                        ) else {
                            continue;
                        };
                        let _guard = handle.enter();
                        for owner in shared.scheduler_owners() {
                            ensure_scheduler(&state, &owner);
                        }
                    }
                });
        log_spawn_failure(self, "orchestration-scheduler-wake", spawned);
    }
}

/// HS2-H1CSSN: the longest a follower thread waits for a file event before it reads its
/// local records again. A stop interrupts the file wait. Where the platform watcher
/// could not start, the follower waits directly on the stop token.
const FOLLOWER_RECHECK: std::time::Duration = std::time::Duration::from_secs(1);

/// HS2-6MNMVB: a person took over, paused or stopped an orchestrator session hosted
/// here; every client refetches its terminals so the drawer shows the new owner.
fn announce_terminal_orchestrator(state: &AppState, terminal_id: &str) {
    state.emit(crate::ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_orchestrator".into(),
        id: terminal_id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// `ensure_watchers` reads run records and spawns tasks; it runs off the async threads
/// and re-enters the runtime only to spawn.
fn ensure_watchers_blocking(state: &AppState, owner: &str) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        let _guard = handle.enter();
        ensure_watchers(state, owner);
        ensure_gate_follower(state, owner);
        // HS2-KXKA7X: and the branch watches of its triggers.
        ensure_branch_watchers(state, owner);
    }
}

/// HS2-KXKA7X: [`ensure_watchers_blocking`] from a thread that holds a handle.
pub(crate) fn ensure_trigger_followers(
    state: &AppState,
    handle: &tokio::runtime::Handle,
    owner: &str,
) {
    let _guard = handle.enter();
    ensure_watchers(state, owner);
    ensure_branch_watchers(state, owner);
}

fn ensure_scheduler_blocking(state: &AppState, owner: &str) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        let _guard = handle.enter();
        ensure_scheduler(state, owner);
    }
}

async fn execute_blocking(
    state: AppState,
    method: Method,
    path: String,
    body: Value,
    requester: Option<String>,
) -> Result<Json<Value>, ApiError> {
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        // Must precede runtime/identity/provider construction, including for an orphan
        // owner that the normal checkout router can no longer resolve.
        if let Some(result) =
            request_cleanup_now(state.machine_home(), method.as_str(), &path, &body)
        {
            return result;
        }
        let runtime = runtime(&state, handle)?;
        match requester {
            Some(requester) => OrchestrationRuntime::clone(&runtime)
                .with_requester(requester)
                .request_now(method.as_str(), &path, &body),
            None => runtime.request_now(method.as_str(), &path, &body),
        }
    })
    .await
    .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "target task failed"))?
    .map(Json)
    .map_err(orchestration_error)
}
pub(crate) async fn read(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    requester: Option<axum::Extension<super::auth::Requester>>,
) -> Result<Json<Value>, ApiError> {
    // HS2-SBQ3T8: the audit cursor travels in the query; the runtime parses it.
    let path = uri
        .path_and_query()
        .map_or_else(|| uri.path().to_owned(), |path| path.as_str().to_owned());
    let requester = if uri.path().ends_with("/target-sessions") {
        requester.map(|axum::Extension(requester)| requester.0)
    } else {
        None
    };
    execute(state, Method::GET, path, Value::Null, requester).await
}

/// HS2-PYP3P1: a machine-local GET of `path` (with its query) for a `tickets` channel producer
/// that a verified checkout's follower started. It takes the route's own path, so it gets the
/// same followers and the same bounded wait as the HTTP long poll.
pub(crate) async fn read_value(state: &AppState, path: String) -> Result<Value, ApiError> {
    execute(state.clone(), Method::GET, path, Value::Null, None)
        .await
        .map(|Json(value)| value)
}

pub(crate) async fn write(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    requester: Option<axum::Extension<super::auth::Requester>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    // HS2-CRBR8X: the hosting machine's session journal names who asked.
    let requester = requester.map(|axum::Extension(requester)| requester.0);
    execute(state, method, uri.path().into(), body, requester).await
}

#[cfg(test)]
mod follower_exit_tests {
    use super::*;
    use std::time::Duration;

    fn stop_test_state(root: &std::path::Path) -> AppState {
        let store = hotsheet_ticketing::FsStore::init(
            root.join("synthetic-store"),
            &hotsheet_ticketing::StoreMetadata::new("HS"),
        )
        .unwrap();
        AppState::new(store, "synthetic-token".into())
            .unwrap()
            .with_machine_home(root.join("synthetic-home"))
    }

    #[tokio::test]
    async fn hs2_7ea0bz_gate_ensure_keeps_the_current_owner_until_a_fresh_step() {
        let root = tempfile::tempdir().unwrap();
        let state = stop_test_state(root.path());
        let tasks = state.orchestration_tasks();
        let owner = "synthetic-checkout-012345";
        let key = format!("{}|gates", loop_key(&state, owner));
        // Hold the real registry at the existing follower's inactive-read boundary.
        assert!(tasks.begin_loop(&key));
        tasks.begin_loop_step(&key);
        ensure_gate_follower(&state, owner);
        ensure_gate_follower(&state, owner);
        assert_eq!(tasks.running_loops(), 0, "no second follower was spawned");
        assert!(!tasks.end_loop_if_unrequested(&key));
        tasks.begin_loop_step(&key);
        assert!(tasks.end_loop_if_unrequested(&key));

        // Once retired, the same entry point may start a replacement. Stop it
        // before its first step and prove the existing shutdown path frees its key.
        ensure_gate_follower(&state, owner);
        assert_eq!(tasks.running_loops(), 1);
        state.begin_stopping();
        assert!(
            state
                .shutdown_orchestration(Duration::from_secs(5))
                .await
                .is_complete()
        );
        assert!(tasks.begin_loop(&key));
        tasks.end_loop(&key);
    }

    #[tokio::test]
    async fn hs2_avahq2_a_writer_remains_owned_through_canceled_and_concurrent_drains() {
        let root = tempfile::tempdir().unwrap();
        let state = stop_test_state(root.path());
        let tasks = state.orchestration_tasks().clone();
        let output = root.path().join("late-write");
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let (worker, path) = (state.clone(), output.clone());
        assert!(tasks.spawn_loop(async move {
            let _ = blocking_step(&worker, move || {
                entered.send(()).unwrap();
                wait.recv().unwrap();
                std::fs::write(path, "synthetic late write").unwrap();
            })
            .await;
        }));
        started.await.unwrap();

        let grace = Duration::from_secs(5);
        let mut canceled = Box::pin(state.shutdown_orchestration(grace));
        assert!(futures_util::poll!(canceled.as_mut()).is_pending());
        drop(canceled);
        let expired = state.shutdown_orchestration(Duration::ZERO).await;
        assert_eq!(expired.loops_outstanding, 1, "{expired:?}");
        assert!(!expired.is_complete());
        assert_eq!(tasks.running_loops(), 1);
        assert!(!output.exists());

        let mut first = Box::pin(state.shutdown_orchestration(grace));
        let mut second = Box::pin(state.shutdown_orchestration(grace));
        assert!(futures_util::poll!(first.as_mut()).is_pending());
        assert!(futures_util::poll!(second.as_mut()).is_pending());
        release.send(()).unwrap();
        let (first, second) = tokio::join!(first, second);
        assert!(
            first.is_complete() && second.is_complete(),
            "{first:?} {second:?}"
        );
        assert_eq!(tasks.running_loops(), 0);
        assert_eq!(
            std::fs::read_to_string(output).unwrap(),
            "synthetic late write"
        );
        let path = root.path().to_owned();
        root.close().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn hs2_avahq2_a_stopped_server_cancels_a_queued_blocking_step() {
        let root = tempfile::tempdir().unwrap();
        let state = stop_test_state(root.path());
        let executor = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        executor.block_on(async {
            let (entered, occupied) = tokio::sync::oneshot::channel();
            let (release, wait) = std::sync::mpsc::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                entered.send(()).unwrap();
                wait.recv().unwrap();
            });
            occupied.await.unwrap();

            let output = root.path().join("queued-write");
            let path = output.clone();
            let mut step = Box::pin(blocking_step(&state, move || {
                std::fs::write(path, "must never run").unwrap();
            }));
            assert!(futures_util::poll!(step.as_mut()).is_pending());
            state.begin_stopping();
            let stopped = futures_util::poll!(step.as_mut());
            // The thread-join helper also queues behind the occupied blocking slot.
            let drain = tokio::time::timeout(
                Duration::from_secs(2),
                state.shutdown_orchestration(Duration::from_millis(20)),
            )
            .await;
            release.send(()).unwrap();
            blocker.await.unwrap();
            assert!(
                drain
                    .expect("drain cannot wait for the blocking pool")
                    .is_complete()
            );
            match stopped {
                std::task::Poll::Ready(result) => assert!(result.is_none()),
                std::task::Poll::Pending => assert!(step.await.is_none()),
            }
            assert!(!output.exists());
        });
    }

    #[test]
    fn hs2_f9rem5_follower_exits_report_failures_and_keep_orderly_shutdown_quiet() {
        let root = tempfile::tempdir().unwrap();
        let store = hotsheet_ticketing::FsStore::init(
            root.path().join("synthetic-store"),
            &hotsheet_ticketing::StoreMetadata::new("HS"),
        )
        .unwrap();
        let home = root.path().join("synthetic-home");
        std::fs::create_dir(&home).unwrap();
        std::fs::write(
            home.join("server-identity.json"),
            "synthetic-corrupt-identity",
        )
        .unwrap();
        let state = AppState::new(store, "synthetic-token".into())
            .unwrap()
            .with_machine_home(&home);
        let captured = tempfile::NamedTempFile::new_in(root.path()).unwrap();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(captured.reopen().unwrap())
            .finish();
        let executor = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        tracing::subscriber::with_default(subscriber, || {
            executor.block_on(async {
                let owner = "synthetic-checkout-012345";
                // HS2-NA5TH8: startup entry points also report an obstructed runtime.
                ensure_watchers(&state, owner);
                ensure_branch_watchers(&state, owner);
                let tasks = state.orchestration_tasks();
                let key = format!("{}|gates", loop_key(&state, owner));
                ensure_gate_follower(&state, owner);
                assert_eq!(tasks.running_loops(), 1);
                // Join while the server's own lifecycle is still running, so the
                // real follower observes the obstructed runtime rather than stopping.
                assert!(tasks.shutdown(Duration::from_secs(5)).await.is_complete());
                assert!(!state.is_stopping());
                assert!(tasks.begin_loop(&key), "failed follower freed its key");
                tasks.end_loop(&key);

                let successful_step = || Ok((41, 42));
                assert_eq!(
                    await_follower_step(
                        &state,
                        "target_watch",
                        "successful-owner",
                        successful_step
                    )
                    .await,
                    Some((41, 42))
                );

                for operation in ["branch_watch", "head_watch"] {
                    let lost = || -> Result<(), OrchestrationError> {
                        std::panic::resume_unwind(Box::new("synthetic blocking step exit"))
                    };
                    assert!(
                        await_follower_step(&state, operation, "private/path name", lost)
                            .await
                            .is_none()
                    );
                }

                state.begin_stopping();
                let waiting = || -> Result<(), OrchestrationError> {
                    panic!("a stopped server must not start this step")
                };
                assert!(
                    await_follower_step(&state, "gate_follow", "stopped-owner", waiting)
                        .await
                        .is_none()
                );
            });
        });

        let log = std::fs::read_to_string(captured.path()).unwrap();
        let reports: Vec<_> = log
            .lines()
            .filter(|line| line.contains("orchestration follower exited"))
            .collect();
        assert_eq!(reports.len(), 3, "{log}");
        let startups: Vec<_> = log
            .lines()
            .filter(|line| line.contains("orchestration best-effort operation failed"))
            .collect();
        assert_eq!(startups.len(), 2, "{log}");
        for (report, operation) in startups
            .iter()
            .zip(["target_watchers_runtime", "branch_watchers_runtime"])
        {
            assert!(report.contains(operation), "{log}");
            assert!(report.contains("synthetic-checkout-012345"), "{log}");
            assert!(report.contains("failure_count="), "{log}");
        }
        assert!(reports[0].contains("operation=gate_follow"), "{log}");
        assert!(reports[0].contains("code=runtime_unavailable"), "{log}");
        assert!(
            reports[0].contains("checkout_id=synthetic-checkout-012345"),
            "{log}"
        );
        for (report, operation) in reports[1..].iter().zip(["branch_watch", "head_watch"]) {
            assert!(report.contains(&format!("operation={operation}")), "{log}");
            assert!(report.contains("code=blocking_task_join_failed"), "{log}");
        }
        assert!(
            reports
                .iter()
                .all(|report| report.contains("failure_count="))
        );
        for private in [
            "synthetic-corrupt-identity",
            "synthetic-token",
            "private/path name",
            "successful-owner",
            "stopped-owner",
            home.to_str().unwrap(),
        ] {
            assert!(!log.contains(private), "{log}");
        }
    }
}

#[cfg(test)]
mod hs2_8z9vhh_tests {
    use axum::response::IntoResponse;
    use hotsheet_ticketing::orchestration::{AdmissionRefusal, OrchestrationError};

    /// HS2-8Z9VHH: a refused admission's body keeps its code and adds the reason, the
    /// limit and the observed value, so a client says what to change.
    #[tokio::test]
    async fn hs2_8z9vhh_a_refused_admission_body_names_its_limit() {
        let error =
            OrchestrationError::AdmissionRefused(Box::new(AdmissionRefusal::session_cap(2, 3)));
        let response = super::orchestration_error(error).into_response();
        assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], "session_admission_refused");
        assert_eq!(
            body["admission"],
            serde_json::json!({
                "reason": "session_cap_reached",
                "setting": "max_sessions",
                "limit": 2,
                "observed": 3
            })
        );
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .contains("already runs 3 AI sessions"),
            "{body}"
        );
    }
}
