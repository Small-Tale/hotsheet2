//! HS2-NEHY0F: start an AI command's session for one existing ticket in a new, visible AI
//! terminal (`docs/39-automation-rules.md` §39.2): a saved command, or one an automation rule
//! builds from its instructions (HS2-V34WMB).
//!
//! Nothing here is a second launch path. The terminal opens through the same `POST /terminals`
//! connect handler the drawer and orchestrator sessions use, under the terminal session's own
//! worker id (`<tool>-<terminal id>`), so any claim that session takes is released when the
//! terminal exits (HS2-1VAW1C).
//!
//! HS2-8Y3M16: the session holds no work claim while its terminal is open, as for a background
//! rule session (HS2-0AK8SE). The claim taken for it only fences the start, so no rule opens a
//! terminal on a ticket someone holds, and it is released before the terminal opens. The
//! session claims the ticket itself before actual work, and the rule chain waits for the
//! terminal's exit instead of a claim's release. The prompt goes on the command line when the tool's plugin
//! declares `[launch] prompt_args`. Otherwise it is pushed through the terminal's session-push
//! adapter; a tool that is not ready yet keeps it pending here, and the same readiness events
//! that retry an orchestrator session's role prompt deliver it once.
//!
//! A pending prompt lives in memory only: a server restart before the tool is ready drops it,
//! and any claim the terminal's session took is released when that terminal exits.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::{Path, State};
use futures_util::future::BoxFuture;
use hotsheet_aitools::session_push::{PushError, PushMessage};
use hotsheet_model::Ulid;
use hotsheet_orchestration::plugin_role_paths;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::ops;

use crate::AppState;
use crate::routes::command_schedules::{
    CommandSource, TicketCommand, TicketSessionStart, ticket_command,
};
use crate::routes::terminals::OpenTerminalReq;
use crate::routes::{claims, session_messages};

/// The lease of a ticket terminal's start fence. HS2-8Y3M16: it is released before the terminal
/// opens, so the lease only bounds a fence a crash left behind.
const CLAIM_MINUTES: i64 = 30;

/// The change-bus kind announcing that a terminal exited (after its session's claims were
/// released, HS2-1VAW1C).
const TERMINAL_EXITED: &str = "terminal_exited";

/// One ticket terminal start: the checkout, the AI command, the exact ticket and the
/// prompt the session receives.
pub(crate) struct TicketTerminalStart<'a> {
    /// The checkout the ticket belongs to.
    pub(crate) reference: &'a str,
    /// A saved AI command, or one a rule builds from its instructions (HS2-V34WMB).
    pub(crate) command: CommandSource<'a>,
    /// The qualified ticket id, `<connection>:<native>`.
    pub(crate) ticket_id: &'a str,
    pub(crate) ticket_slug: &'a str,
    /// Only this AI tool, when the rule names one.
    pub(crate) tool: Option<&'a str>,
    pub(crate) prompt: &'a str,
    /// The claim note, naming what started the session.
    pub(crate) claim_note: &'a str,
}

/// Prompts waiting for their terminal's tool to take messages, keyed by terminal id.
pub(crate) type PendingPrompts = Arc<Mutex<HashMap<String, PendingPrompt>>>;

/// A prompt waiting for one terminal's tool.
#[derive(Debug, Clone, Default)]
pub(crate) struct PendingPrompt {
    text: String,
    /// A push is under way; a readiness event that lands meanwhile sets `again` instead of
    /// pushing a second time.
    attempting: bool,
    again: bool,
}

/// What one push of a pending prompt established.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PromptPush {
    /// The tool has it, or its adapter keeps it and delivers it itself.
    Delivered,
    /// The tool cannot take it yet; a readiness event tries again.
    NotReady,
    /// The tool will never take it.
    Refused,
}

/// Open a new AI terminal for `start`'s ticket: try each provider of the saved AI command in
/// order, fence the start with a claim for that terminal's session, open the terminal, name it,
/// and send the prompt. A provider whose plugin can neither take a first prompt nor be messaged
/// is skipped before anything is claimed; a terminal that fails to open lets the next provider
/// be tried. A ticket another worker holds starts nothing.
///
/// HS2-8Y3M16: the fence claim is released before the terminal opens, so the session holds no
/// work claim while its terminal is open and a worker's `claim` succeeds meanwhile. A started
/// terminal also returns its exit: a future that resolves once the terminal has exited and its
/// session's claims were released.
pub(crate) async fn start_ai_terminal_for_ticket(
    state: &AppState,
    start: TicketTerminalStart<'_>,
) -> (TicketSessionStart, Option<BoxFuture<'static, ()>>) {
    let failed = |reason| (TicketSessionStart::Failed { reason }, None);
    let saved = start.command.is_saved();
    let TicketCommand {
        checkout,
        command,
        definitions,
        candidates,
        ..
    } = match ticket_command(state, start.reference, start.command, start.tool).await {
        Ok(resolved) => resolved,
        Err(reason) => return failed(reason),
    };
    let (entry, native_id) =
        match claims::checkout_claim_entry(state, start.reference, start.ticket_id) {
            Ok(owner) => owner,
            Err(_) => return failed("ticket_source_unavailable"),
        };
    let ticket = match entry.resolve(&native_id) {
        // HS2-7P7ZXK: only automation rules open these terminals; a Backlog match stays Backlog.
        Ok(Some(ticket))
            if crate::routes::command_schedules::rule_session_may_start(ticket.status) =>
        {
            ticket
        }
        Ok(Some(_)) => return failed("ticket_inactive"),
        _ => return failed("ticket_unavailable"),
    };
    let mut failure = "ai_provider_unavailable";
    for provider in candidates {
        if state.is_stopping() {
            return failed("host_stopping");
        }
        let Some((at_launch, pushes)) = plugin_role_paths(&provider.tool, &state.plugin_dirs)
        else {
            continue;
        };
        if !at_launch && !pushes {
            failure = "terminal_prompt_unsupported";
            continue;
        }
        let terminal_id = Ulid::new().to_string();
        let worker = hotsheet_aitools::session_worker_id(&provider.tool, &terminal_id);
        let now = crate::now();
        match ops::claim_with_options(
            &entry.store,
            &ticket.id,
            &now,
            now.plus_minutes(CLAIM_MINUTES),
            &worker,
            Some(start.claim_note.to_owned()),
            None,
            // HS2-QZVKDV: only automation rules start these sessions; they keep the status,
            // Backlog included (HS2-GC7T9C).
            crate::routes::command_schedules::rule_claim_start(true),
            // HS2-0YMSNB: a rule session keeps the status, so it writes no activity.
            None,
        ) {
            Ok(claimed) => state.changed_in(&entry, "claimed", &claimed),
            Err(ops::OpError::WrongWorker { .. } | ops::OpError::ClaimUnavailable { .. }) => {
                return failed("ticket_claimed");
            }
            Err(_) => return failed("ticket_claim_failed"),
        }
        // HS2-8Y3M16: the claim only fenced the start. Hand it back before the terminal opens,
        // so the session holds no work claim while its terminal is open.
        if !crate::routes::command_schedules::release_worker_claim(
            state,
            start.reference,
            start.ticket_id,
            &worker,
        )
        .await
        {
            return failed("ticket_release_failed");
        }
        if !at_launch {
            // Pending before the terminal exists, so a readiness event that lands during the
            // launch is not lost.
            hold(state, &terminal_id, start.prompt);
        }
        // Subscribed before the terminal opens, so an early exit is never missed.
        let events = state.subscribe();
        let request = OpenTerminalReq {
            command: None,
            shell_command: None,
            args: Vec::new(),
            cwd: Some(checkout.root.clone()),
            id: Some(terminal_id.clone()),
            connect: Some(provider.tool.clone()),
            native_auth_profile: None,
            model: provider.model.clone(),
            effort: provider.effort.clone(),
            session_role: None,
            initial_prompt: at_launch.then(|| start.prompt.to_owned()),
            launch_within_ms: None,
            continue_from: None,
        };
        if crate::open_terminal_impl(State(state.clone()), Json(request))
            .await
            .is_err()
        {
            forget(state, &terminal_id);
            failure = "terminal_launch_failed";
            continue;
        }
        // The tab is named for the command and the ticket; a terminal that could not be named
        // still runs.
        let name = terminal_name(&command.title, start.ticket_slug);
        if let Ok(body) = serde_json::from_value(serde_json::json!({ "name": name })) {
            let _ =
                crate::rename_terminal(State(state.clone()), Path(terminal_id.clone()), Json(body))
                    .await;
        }
        // A saved command's run joins its history like a manual run in a terminal; a rule's
        // own instructions have no history to join (HS2-V34WMB).
        if saved {
            state.commands.replace_project(
                checkout.id.clone(),
                checkout.root.clone().into(),
                definitions,
            );
            let _ = state.commands.record_launch_with_failure_for(
                &checkout.id,
                &command.id,
                crate::commands::CommandLaunch {
                    kind: crate::commands::LaunchKind::Ai,
                    ticket_id: Some(native_id),
                    ticket_slug: Some(start.ticket_slug.to_owned()),
                    tool: Some(provider.tool.clone()),
                    terminal_id: Some(terminal_id.clone()),
                    terminal_label: Some(name),
                },
                None,
            );
        }
        // Every client lists the new terminal without waiting for its tool to connect.
        announce_terminal(state, &terminal_id);
        if !at_launch {
            retry(state, &terminal_id);
        }
        let exit = terminal_exit(state.clone(), events, terminal_id);
        return (
            TicketSessionStart::Started {
                tool: provider.tool,
            },
            Some(exit),
        );
    }
    failed(failure)
}

/// HS2-8Y3M16: resolves once terminal `terminal_id` has exited, which the terminal's watch
/// announces after it released every claim the session's worker held (HS2-1VAW1C). A lagging
/// subscriber checks whether the terminal's connection is gone, so an exit is never lost; a
/// closed bus ends the wait.
pub(crate) fn terminal_exit(
    state: AppState,
    mut events: tokio::sync::broadcast::Receiver<crate::ChangeEvent>,
    terminal_id: String,
) -> BoxFuture<'static, ()> {
    use tokio::sync::broadcast::error::RecvError;
    Box::pin(async move {
        loop {
            match events.recv().await {
                Ok(event) if event.kind == TERMINAL_EXITED && event.id == terminal_id => return,
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => {
                    let gone = state
                        .drive_registry()
                        .lock_or_recover()
                        .get(&terminal_id)
                        .is_none();
                    if gone {
                        return;
                    }
                }
                Err(RecvError::Closed) => return,
            }
        }
    })
}

/// The tab name of a ticket terminal: the command's title and the ticket's slug.
pub(crate) fn terminal_name(command_title: &str, slug: &str) -> String {
    let title = command_title.trim();
    if title.is_empty() {
        slug.to_owned()
    } else {
        format!("{title} · {slug}")
    }
}

/// Keep `text` for terminal `terminal_id` until its tool can take it.
pub(crate) fn hold(state: &AppState, terminal_id: &str, text: &str) {
    state.ticket_terminal_prompts.lock_or_recover().insert(
        terminal_id.to_owned(),
        PendingPrompt {
            text: text.to_owned(),
            ..PendingPrompt::default()
        },
    );
}

/// Drop a terminal's pending prompt (its terminal exited, or never opened).
pub(crate) fn forget(state: &AppState, terminal_id: &str) {
    state
        .ticket_terminal_prompts
        .lock_or_recover()
        .remove(terminal_id);
}

/// A readiness event for `terminal_id`: push its pending prompt, if any, off the async
/// threads. Nothing pending does nothing.
pub(crate) fn retry(state: &AppState, terminal_id: &str) {
    if state.is_stopping()
        || !state
            .ticket_terminal_prompts
            .lock_or_recover()
            .contains_key(terminal_id)
    {
        return;
    }
    let (state, terminal_id) = (state.clone(), terminal_id.to_owned());
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            handle.spawn_blocking(move || deliver(&state, &terminal_id, push));
        }
        Err(_) => {
            deliver(&state, &terminal_id, push);
        }
    }
}

/// Push a terminal's pending prompt with `attempt` until it is delivered or refused, or the
/// tool is not ready and no readiness event landed during the push. Only one push is under
/// way per terminal; a concurrent call asks it to try again instead of pushing twice.
pub(crate) fn deliver(
    state: &AppState,
    terminal_id: &str,
    attempt: impl Fn(&AppState, &str, &str) -> PromptPush,
) -> Option<PromptPush> {
    let prompts = &state.ticket_terminal_prompts;
    loop {
        let text = {
            let mut pending = prompts.lock_or_recover();
            let entry = pending.get_mut(terminal_id)?;
            if entry.attempting {
                entry.again = true;
                return None;
            }
            entry.attempting = true;
            entry.again = false;
            entry.text.clone()
        };
        let outcome = attempt(state, terminal_id, &text);
        let mut pending = prompts.lock_or_recover();
        let entry = pending.get_mut(terminal_id)?;
        match outcome {
            PromptPush::Delivered | PromptPush::Refused => {
                pending.remove(terminal_id);
                if outcome == PromptPush::Refused {
                    tracing::warn!(
                        terminal = terminal_id,
                        "a ticket terminal's tool refused its prompt"
                    );
                }
                return Some(outcome);
            }
            PromptPush::NotReady => {
                entry.attempting = false;
                if !entry.again {
                    return Some(outcome);
                }
            }
        }
    }
}

/// One push through the terminal's session-push adapter.
fn push(state: &AppState, terminal_id: &str, text: &str) -> PromptPush {
    let Some(adapter) = session_messages::adapter(state, terminal_id) else {
        return PromptPush::NotReady;
    };
    match adapter.message(&PushMessage::Prompt {
        text: text.to_owned(),
        banner: None,
    }) {
        // HS2-4R5MNJ: a held prompt is the adapter's to deliver once the tool is ready.
        Ok(_) | Err(PushError::Held(_)) => PromptPush::Delivered,
        Err(PushError::Unreachable(_) | PushError::NotStarted(_)) => PromptPush::NotReady,
        Err(PushError::Unsupported(_) | PushError::Invalid(_) | PushError::Rejected { .. }) => {
            PromptPush::Refused
        }
    }
}

fn announce_terminal(state: &AppState, terminal_id: &str) {
    state.emit(crate::ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_ai_connection".into(),
        id: terminal_id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hotsheet_ticketing::{FsStore, StoreMetadata};

    fn state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
        let state = AppState::new(store, "secret".into())
            .unwrap()
            .with_machine_home(dir.path().join("home"));
        (dir, state)
    }

    #[test]
    fn hs2_nehy0f_names_the_tab_for_the_command_and_ticket() {
        assert_eq!(
            terminal_name(" Process UX intake ", "HS-1"),
            "Process UX intake · HS-1"
        );
        assert_eq!(terminal_name("  ", "HS-1"), "HS-1");
    }

    /// A tool that is not ready keeps the prompt; the next readiness event delivers it once,
    /// and nothing is left to deliver again.
    #[test]
    fn hs2_nehy0f_a_pending_prompt_is_delivered_once_when_the_tool_is_ready() {
        let (_dir, state) = state();
        hold(&state, "t1", "Work HS-1.");
        let pushes = AtomicUsize::new(0);
        let ready = std::sync::atomic::AtomicBool::new(false);
        let attempt = |_: &AppState, _: &str, text: &str| {
            assert_eq!(text, "Work HS-1.");
            pushes.fetch_add(1, Ordering::SeqCst);
            if ready.load(Ordering::SeqCst) {
                PromptPush::Delivered
            } else {
                PromptPush::NotReady
            }
        };
        assert_eq!(deliver(&state, "t1", attempt), Some(PromptPush::NotReady));
        ready.store(true, Ordering::SeqCst);
        assert_eq!(deliver(&state, "t1", attempt), Some(PromptPush::Delivered));
        assert_eq!(deliver(&state, "t1", attempt), None);
        assert_eq!(pushes.load(Ordering::SeqCst), 2);
        // Another terminal, or one forgotten, has nothing pending.
        hold(&state, "t2", "Work HS-2.");
        forget(&state, "t2");
        assert_eq!(deliver(&state, "t2", attempt), None);
    }

    /// A readiness event that lands while a push is under way does not push a second time; it
    /// makes the push that is under way try again when that one found the tool not ready.
    #[test]
    fn hs2_nehy0f_a_readiness_event_during_a_push_retries_instead_of_pushing_twice() {
        let (_dir, state) = state();
        hold(&state, "t1", "Work HS-1.");
        let pushes = AtomicUsize::new(0);
        let concurrent = std::cell::Cell::new(None);
        let attempt = |state: &AppState, id: &str, _: &str| {
            let count = pushes.fetch_add(1, Ordering::SeqCst);
            if count == 0 {
                // A readiness event arrives during the first push.
                concurrent.set(Some(deliver(
                    state,
                    id,
                    |_: &AppState, _: &str, _: &str| panic!("a second push ran concurrently"),
                )));
                PromptPush::NotReady
            } else {
                PromptPush::Delivered
            }
        };
        assert_eq!(deliver(&state, "t1", attempt), Some(PromptPush::Delivered));
        assert_eq!(concurrent.get(), Some(None));
        assert_eq!(pushes.load(Ordering::SeqCst), 2);
        // A refusal drops the prompt.
        hold(&state, "t3", "Work HS-3.");
        assert_eq!(
            deliver(&state, "t3", |_: &AppState, _: &str, _: &str| {
                PromptPush::Refused
            }),
            Some(PromptPush::Refused)
        );
        assert_eq!(deliver(&state, "t3", attempt), None);
    }
}
