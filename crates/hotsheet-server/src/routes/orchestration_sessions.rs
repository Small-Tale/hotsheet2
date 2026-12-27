//! HS2-GDJXGZ: this server as the terminal host of orchestrator-started sessions
//! (`docs/26-orchestration-projects.md` §26.16).
//!
//! Nothing here is a second launch path. A session starts through the same
//! `POST /terminals` connect handler the drawer uses, is listed from the same terminal
//! list, stops through the same kill handler, and is labelled by the saved tab name
//! every client of this server already shows.
use crate::AppState;
use crate::routes::terminals::{OpenTerminalReq, try_live_terminal_infos};
use axum::Json;
use axum::extract::{Path, State};
use hotsheet_aitools::session_push::{PushError, PushMessage};
use hotsheet_orchestration::{
    HostLaunch, HostSessionState, Launched, PushAttempt, SessionHost, SessionHostError, ToolSetup,
    plugin_reports_start, plugin_role_paths, target_tool_setup,
};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::checkouts::Checkout;

/// The host the shared orchestration runtime asks from inside this server. It is
/// called on a blocking thread, so it may wait for the terminal host's answer.
pub(crate) struct ServerSessions {
    pub(crate) state: AppState,
    pub(crate) runtime: tokio::runtime::Handle,
}

impl SessionHost for ServerSessions {
    fn prepare(&self, checkout: &Checkout, tool: &str) -> Result<ToolSetup, SessionHostError> {
        // HS2-WEFJV8: the project's own headless setup, with this server's plugins.
        let setup = target_tool_setup(
            checkout,
            tool,
            Some(self.state.store.root()),
            &self.state.plugin_dirs,
        )?;
        // Setting a tool up changes its plugin state; the next discovery must rescan.
        self.state.invalidate_ai_tool_discovery();
        Ok(setup)
    }

    fn start(
        &self,
        checkout: &Checkout,
        launch: &HostLaunch,
    ) -> Result<Launched, SessionHostError> {
        // HS2-KM9CTG: a stopping server launches nothing. The start stays requested and
        // is repeated on whichever server hosts the checkout next.
        if self.state.is_stopping() {
            return Err(SessionHostError::Unavailable);
        }
        let prompt_at_launch = plugin_role_paths(&launch.tool, &self.state.plugin_dirs)
            .is_some_and(|(at_launch, _)| at_launch);
        let request = OpenTerminalReq {
            command: None,
            shell_command: None,
            args: Vec::new(),
            cwd: Some(checkout.root.clone()),
            id: Some(launch.session_id.clone()),
            connect: Some(launch.tool.clone()),
            native_auth_profile: None,
            model: launch.model.clone(),
            effort: launch.effort.clone(),
            session_role: Some(launch.role.code().to_owned()),
            initial_prompt: Some(launch.role_prompt.clone()),
            // The in-process host waits for its own launch, so nothing is fenced.
            launch_within_ms: None,
            continue_from: None,
        };
        self.runtime
            .block_on(crate::open_terminal_impl(
                State(self.state.clone()),
                Json(request),
            ))
            .map(|_| ())
            .map_err(|_| SessionHostError::Refused)?;
        // The label is the saved tab name; a session that could not be named still runs.
        if let Ok(name) = serde_json::from_value(serde_json::json!({"name": launch.label})) {
            let _ = self.runtime.block_on(crate::rename_terminal(
                State(self.state.clone()),
                Path(launch.session_id.clone()),
                Json(name),
            ));
        }
        Ok(Launched { prompt_at_launch })
    }

    fn sessions(&self, _: &Checkout) -> Option<Vec<HostSessionState>> {
        // HS2-KM9CTG: a stopping server cannot vouch for its terminals, so nothing is
        // concluded from it: its sessions are not reported lost as they go down.
        if self.state.is_stopping() {
            return None;
        }
        let infos = self
            .runtime
            .block_on(try_live_terminal_infos(&self.state))
            .ok()?;
        // HS2-5RYXNN: a hook report since its launch says its tool got past any
        // first-run question; one whose plugin reports a start and has not may be
        // waiting on a person in its terminal.
        let reported = |id: &str| {
            self.state
                .terminal_ai_connections
                .lock_or_recover()
                .contains_key(id)
                || self
                    .state
                    .terminal_ai_last_reports
                    .lock_or_recover()
                    .contains_key(id)
        };
        Some(
            infos
                .into_iter()
                .filter(|info| info.alive && info.kind == hotsheet_terminals::TerminalKind::Ai)
                .map(|info| HostSessionState {
                    reported: info
                        .tool
                        .as_deref()
                        .is_some_and(|tool| plugin_reports_start(tool, &self.state.plugin_dirs))
                        .then(|| reported(&info.id)),
                    session_id: info.id,
                    busy: info.busy,
                    idle_since_ms: info.idle_since_ms,
                })
                .collect(),
        )
    }

    fn stopping(&self) -> bool {
        self.state.is_stopping()
    }

    fn stop(&self, _: &Checkout, session_id: &str) -> Result<(), SessionHostError> {
        self.runtime
            .block_on(crate::kill_terminal(
                State(self.state.clone()),
                Path(session_id.to_owned()),
            ))
            .map(|_| ())
            .map_err(|_| SessionHostError::Refused)
    }

    fn join_role(&self, _: &Checkout, session_id: &str, text: &str) -> PushAttempt {
        let Some(adapter) = crate::routes::session_messages::adapter(&self.state, session_id)
        else {
            // No address yet. A tool that can take messages registers one when it is
            // ready (a SessionStart hook reports it); one that cannot never will.
            let tool = self
                .state
                .drive_registry
                .lock_or_recover()
                .get(session_id)
                .map(|connection| connection.tool.clone());
            let pushes = tool
                .and_then(|tool| plugin_role_paths(&tool, &self.state.plugin_dirs))
                .is_some_and(|(_, pushes)| pushes);
            return if pushes {
                PushAttempt::NotReady
            } else {
                PushAttempt::Unsupported
            };
        };
        match adapter.message(&PushMessage::Prompt {
            text: text.to_owned(),
            banner: None,
        }) {
            Ok(_) => PushAttempt::Delivered,
            Err(PushError::Unreachable(_) | PushError::NotStarted(_)) => PushAttempt::NotReady,
            // HS2-4R5MNJ: kept by the adapter until the tool can take it; not delivered.
            Err(PushError::Held(_)) => PushAttempt::Held,
            Err(PushError::Unsupported(_)) => PushAttempt::Unsupported,
            Err(PushError::Invalid(_) | PushError::Rejected { .. }) => PushAttempt::Rejected,
        }
    }
}

/// HS2-257Q2Z: the change-event kind of a hosted session's exit or finished turn, on
/// the event stream of its checkout. The hosted target feed carries it to an
/// orchestrator on another server. Identifiers only.
pub(crate) const SESSION_CHANGE_KIND: &str = "orchestration_session";

/// HS2-95SWQ4: an AI terminal of this server ended or finished a turn. When an
/// orchestrator started it, the scheduler following on this machine is woken through
/// its marker, so it learns of the exit or the safe point from the change itself and
/// never by asking on a timer. HS2-257Q2Z: the change is also published on this
/// server's event stream for the session's checkout, so an orchestrator on another
/// server following that target learns it the same way. Any other terminal changes
/// nothing.
pub(crate) fn note_session_change(state: &AppState, terminal_id: &str) {
    // HS2-2DPGDY: a finished turn is a sign the tool is ready for its role.
    retry_role(state, terminal_id);
    // HS2-NEHY0F: and for an automation rule's ticket terminal prompt.
    super::ticket_terminals::retry(state, terminal_id);
    spawn_session_callback(state, terminal_id, |state, terminal_id| {
        let home = state.machine_home();
        let registry = hotsheet_ticketing::orchestration::HostedSessionRegistry::new(home);
        if !registry.hosts(terminal_id).unwrap_or(false) {
            return;
        }
        hotsheet_orchestration::OrchestrationRuntime::scheduler_wake_at(home);
        let Ok(Some(hosted)) = registry.by_session(terminal_id) else {
            return;
        };
        state.emit(crate::ChangeEvent {
            live: None,
            cursor: None,
            store: hosted.checkout_id,
            kind: SESSION_CHANGE_KIND.into(),
            id: terminal_id.to_owned(),
            slug: String::new(),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        });
    });
}

/// HS2-2DPGDY: an AI terminal of this server may just have become ready for a message:
/// its push address was registered, or it finished a turn. A role prompt an
/// orchestrator's start left pending is tried again, bounded in number and time.
/// HS2-9QQ0M9: so is a pending request (HS2-R7QH35), which the runtime retries on
/// the same events after the role; checking only the role prompt here dropped them.
/// Any other terminal changes nothing. Never called on a timer.
pub(crate) fn retry_role(state: &AppState, terminal_id: &str) {
    retry_role_with(state, terminal_id, |state, terminal_id, handle| {
        let Ok(runtime) = super::orchestration::server_runtime(state, handle) else {
            return;
        };
        if let Err(error) = runtime.hosted_role_retry_now(terminal_id) {
            tracing::warn!(code = error.code(), "role prompt retry failed");
        }
    });
    retry_planner_permissions(state, terminal_id);
}

/// HS2-REMFB3: a registration or finished turn can make a planner ready for a
/// permission decision that arrived while it was active. This does not depend on
/// a pending role prompt, or tell any other terminal about the decision.
fn retry_planner_permissions(state: &AppState, terminal_id: &str) {
    if state.is_stopping() {
        return;
    }
    let hosted =
        hotsheet_ticketing::orchestration::HostedSessionRegistry::new(state.machine_home())
            .by_session(terminal_id)
            .ok()
            .flatten()
            .is_some_and(|session| {
                session.role == hotsheet_ticketing::orchestration::SessionRole::Planner
                    && session.ended_at_ms.is_none()
            });
    if !hosted {
        return;
    }
    let handle = tokio::runtime::Handle::current();
    spawn_session_callback(state, terminal_id, move |state, terminal_id| {
        let Ok(runtime) = super::orchestration::server_runtime(state, handle) else {
            return;
        };
        if let Err(error) =
            runtime.notify_planner_permissions(Some(terminal_id), super::permissions::now_ms())
        {
            tracing::warn!(
                code = error.code(),
                "planner permission notice retry failed"
            );
        }
    });
}

fn retry_role_with(
    state: &AppState,
    terminal_id: &str,
    retry: impl FnOnce(&AppState, &str, tokio::runtime::Handle) + Send + 'static,
) {
    if state.is_stopping() {
        return;
    }
    // Preserve eligibility at the readiness event. This snapshot only reads the registry.
    let hosted =
        hotsheet_ticketing::orchestration::HostedSessionRegistry::new(state.machine_home())
            .by_session(terminal_id)
            .ok()
            .flatten()
            .is_some_and(|session| session.awaits_push());
    if hosted {
        let handle = tokio::runtime::Handle::current();
        spawn_session_callback(state, terminal_id, move |state, terminal_id| {
            retry(state, terminal_id, handle);
        });
    }
}

/// HS2-AVAHQ2: terminal notifications may write the registry or a wake marker.
/// Shutdown rejects a new callback and joins a blocking callback already at work.
fn spawn_session_callback(
    state: &AppState,
    terminal_id: &str,
    callback: impl FnOnce(&AppState, &str) + Send + 'static,
) {
    let worker = state.clone();
    let terminal_id = terminal_id.to_owned();
    state.orchestration_tasks().spawn_loop(async move {
        let callback_state = worker.clone();
        let _ = super::orchestration::blocking_step(&worker, move || {
            callback(&callback_state, &terminal_id);
        })
        .await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_ticketing::orchestration::{
        HostedSessionRegistry, NewHostedSession, SessionOrigin, SessionRole, Transaction,
    };
    use hotsheet_ticketing::{FsStore, StoreMetadata};
    use std::time::Duration;

    struct TestClock;
    impl hotsheet_ticketing::Clock for TestClock {
        fn now_ms(&self) -> u64 {
            1_000
        }
    }

    struct TestRng;
    impl hotsheet_ticketing::Rng for TestRng {
        fn next_u128(&mut self) -> u128 {
            41
        }
    }

    #[tokio::test]
    async fn hs2_avahq2_shutdown_joins_a_replacement_planner_role_retry() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let store = FsStore::init(root.path().join("store"), &StoreMetadata::new("TST")).unwrap();
        let state = AppState::new(store, "synthetic-token".into())
            .unwrap()
            .with_machine_home(home.clone());
        let registry = HostedSessionRegistry::new(&home);
        let checkout = "synthetic-project";
        let operation = "replacement-planner";
        let (planner, _) = registry
            .reserve(
                checkout,
                &NewHostedSession {
                    account: None,
                    operation_id: operation.into(),
                    tool: "claude".into(),
                    model: None,
                    effort: None,
                    role: SessionRole::Planner,
                    origin: SessionOrigin {
                        owner_checkout_id: checkout.into(),
                        project: "Synthetic project".into(),
                        run_id: None,
                        ticket: None,
                    },
                },
                &mut Transaction {
                    clock: &TestClock,
                    rng: &mut TestRng,
                },
            )
            .unwrap();
        registry.mark_started(checkout, operation).unwrap();
        registry.role_asking(checkout, operation).unwrap();
        registry
            .role_attempt(checkout, operation, Some(PushAttempt::NotReady), 1_050)
            .unwrap();

        let grace = Duration::from_secs(5);
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let expected_terminal = planner.session_id.clone();
        retry_role_with(&state, &planner.session_id, move |state, terminal_id, _| {
            assert_eq!(terminal_id, expected_terminal);
            entered.send(()).unwrap();
            if wait.recv_timeout(grace).is_err() {
                return;
            }
            HostedSessionRegistry::new(state.machine_home())
                .role_attempt(checkout, operation, Some(PushAttempt::NotReady), 1_100)
                .unwrap();
        });
        tokio::time::timeout(grace, started).await.unwrap().unwrap();

        let outstanding = state.shutdown_orchestration(Duration::ZERO).await;
        assert_eq!(outstanding.loops_outstanding, 1, "{outstanding:?}");
        assert_eq!(
            registry
                .get(checkout, operation)
                .unwrap()
                .unwrap()
                .role_delivery
                .attempts,
            1,
        );

        release.send(()).unwrap();
        assert!(state.shutdown_orchestration(grace).await.is_complete());

        let (unexpected, mut stopped) = tokio::sync::oneshot::channel();
        retry_role_with(&state, &planner.session_id, move |_, _, _| {
            let _ = unexpected.send(());
        });
        assert!(matches!(
            stopped.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        assert!(state.shutdown_orchestration(grace).await.is_complete());
        assert_eq!(
            registry
                .get(checkout, operation)
                .unwrap()
                .unwrap()
                .role_delivery
                .attempts,
            2,
        );
        let path = root.path().to_path_buf();
        assert!(
            root.close().is_ok(),
            "remove drained synthetic scratch root"
        );
        assert!(!path.exists());
    }
}
