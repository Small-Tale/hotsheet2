//! The native lifecycle-hook permission adapter (`docs/05` §5.7). Claude Code and Codex
//! invoke a configured command with documented hook JSON on stdin and read a decision on
//! stdout. Their `PermissionRequest` contracts intentionally share the same shape. This
//! module is the pure mapping between that contract and Hot Sheet's `(tool, action)` key;
//! the effectful part (read the running server's URL/secret from the env, POST
//! `/permissions/ask`, block for a human) lives in the `permission-hook` subcommand.

use serde_json::{Value, json};
use std::time::Duration;

/// A native lifecycle-hook permission decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookDecision {
    /// Auto-approve the tool use.
    Allow,
    /// Block it (Claude surfaces the reason).
    Deny,
    /// Defer to Claude's normal permission flow — used when Hot Sheet isn't governing this
    /// run (no server), so an always-installed hook never silently auto-approves.
    Ask,
}

/// Permission lifecycle event carried by the hook input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionHookEvent {
    /// Fires before every tool use. Hot Sheet consumes this only for marked headless runs.
    PreToolUse,
    /// Fires only when interactive Claude is about to present a native permission dialog.
    PermissionRequest,
    /// Any unrelated or malformed invocation; the adapter must leave it alone.
    Other,
}

/// Classify the lifecycle event so interactive prompts and headless tool calls can use
/// their distinct Claude response schemas.
pub fn permission_hook_event(input: &Value) -> PermissionHookEvent {
    match input.get("hook_event_name").and_then(Value::as_str) {
        Some("PreToolUse") => PermissionHookEvent::PreToolUse,
        Some("PermissionRequest") => PermissionHookEvent::PermissionRequest,
        _ => PermissionHookEvent::Other,
    }
}

/// A session lifecycle event the same adapter reports to the terminal it runs in (HS2-HJ4D1H).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionHookEvent {
    /// Claude is presenting AskUserQuestion in the terminal.
    QuestionAsked {
        question: String,
        tool_use_id: String,
        questions: Value,
    },
    /// The question tool returned or failed.
    QuestionResolved { tool_use_id: String },
    /// Claude Code's `StopFailure`: the turn ended on an API error (for example `overloaded`,
    /// "Selected model is at capacity") and the session is waiting for the user.
    Halted { error_type: String, message: String },
    /// `UserPromptSubmit` or a successful `Stop`: the earlier halt is over.
    Resumed,
    /// `SessionStart`: an AI session began (or resumed) with Hot Sheet's hooks active, so the
    /// terminal is connected to Hot Sheet (HS2-EV1XK3). A tool skips an untrusted or missing
    /// hook, so a terminal whose session never reports this keeps its prompts to itself.
    Connected,
    /// `SessionEnd`: the AI session ended, so the terminal is no longer connected.
    Disconnected,
}

/// Classify a session lifecycle event; `None` for permission and unrelated events.
pub fn session_hook_event(input: &Value) -> Option<SessionHookEvent> {
    let text = |key: &str| {
        input
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    match input.get("hook_event_name").and_then(Value::as_str) {
        Some("PreToolUse")
            if input.get("tool_name").and_then(Value::as_str) == Some("AskUserQuestion") =>
        {
            let question = input
                .get("tool_input")
                .and_then(|tool| tool.get("questions"))
                .and_then(Value::as_array)
                .and_then(|questions| questions.first())
                .and_then(|first| first.get("question"))
                .and_then(Value::as_str)
                .unwrap_or("Claude has a question for you.")
                .trim();
            Some(SessionHookEvent::QuestionAsked {
                question: question.to_owned(),
                tool_use_id: text("tool_use_id").unwrap_or_default(),
                questions: input["tool_input"]["questions"].clone(),
            })
        }
        Some("PostToolUse" | "PostToolUseFailure")
            if input.get("tool_name").and_then(Value::as_str) == Some("AskUserQuestion") =>
        {
            Some(SessionHookEvent::QuestionResolved {
                tool_use_id: text("tool_use_id").unwrap_or_default(),
            })
        }
        Some("StopFailure") => Some(SessionHookEvent::Halted {
            // Current Claude reports `error` as the error type and `last_assistant_message` as
            // the rendered diagnostic. Keep the older fields for existing installations.
            error_type: text("error_type")
                .or_else(|| text("error"))
                .unwrap_or_else(|| "unknown".to_owned()),
            message: text("error_message")
                .or_else(|| text("last_assistant_message"))
                .unwrap_or_else(|| {
                    "The AI session could not complete its response. You can try again.".to_owned()
                }),
        }),
        Some("UserPromptSubmit" | "Stop") => Some(SessionHookEvent::Resumed),
        Some("SessionStart") => Some(SessionHookEvent::Connected),
        Some("SessionEnd") => Some(SessionHookEvent::Disconnected),
        _ => None,
    }
}

/// Whether Hot Sheet should replace Claude's permission handling for this event.
pub fn should_bridge_permission(event: PermissionHookEvent, headless_pre_tool: bool) -> bool {
    event == PermissionHookEvent::PermissionRequest
        || event == PermissionHookEvent::PreToolUse && headless_pre_tool
}

/// Only an interactive permission request proves a terminal's live hook connection.
/// Headless PreToolUse has no interactive session to display as connected.
pub fn permission_terminal_id(
    event: PermissionHookEvent,
    terminal_id: Option<&str>,
) -> Option<&str> {
    (event == PermissionHookEvent::PermissionRequest)
        .then_some(terminal_id?)
        .filter(|id| !id.is_empty())
}

/// The Hot Sheet terminal a hook may report to (HS2-4J7WCV): `terminal`, the inherited
/// `HOTSHEET_TERMINAL_ID`, unless `shared_host` says the hook runs under a host serving many
/// sessions (the Codex app-server daemon), whose environment belongs to whichever session
/// started it. A hook there reports no terminal, so a prompt is never pinned to the wrong tab.
/// `shared_host` is consulted only for a non-empty id, so a hook outside a Hot Sheet terminal
/// never reads the process table.
pub fn trusted_terminal_id(
    terminal: Option<String>,
    shared_host: impl FnOnce() -> bool,
) -> Option<String> {
    terminal
        .filter(|id| !id.is_empty())
        .filter(|_| !shared_host())
}

/// The project a permission ask names (HS2-HSFVHC): the inherited one, unless the hook runs under
/// a shared host whose environment belongs to whichever session started it. Such a hook names
/// none and sends its input's `cwd`, which the server resolves to the containing checkout, so a
/// Codex ask is not filed under another project (and never reached a remote tab).
#[must_use]
pub fn permission_project(inherited: Option<String>, shared_host: bool) -> String {
    if shared_host {
        String::new()
    } else {
        inherited.unwrap_or_default()
    }
}

/// Map a native hook **input** to the bridge's `(tool, action)` rule key. The
/// action is the command (Bash), else a file path (Edit/Write/Read), else empty — the same
/// coarse key codex uses, so an `Always` rule remembered on one transport matches the other.
pub fn hook_tool_action(input: &Value) -> (String, String) {
    let tool = input
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tool_input = input.get("tool_input");
    let action = tool_input
        .and_then(|t| {
            t.get("command")
                .and_then(Value::as_str)
                .or_else(|| t.get("file_path").and_then(Value::as_str))
                .or_else(|| t.get("path").and_then(Value::as_str))
                .map(str::to_string)
        })
        .or_else(|| {
            tool_input
                .filter(|value| !value.is_null())
                .map(Value::to_string)
        })
        .unwrap_or_default();
    (tool, action)
}

/// The connection id the provider reports (its `session_id`), for route-back attribution.
pub fn hook_connection(input: &Value) -> String {
    input
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("interactive-hook")
        .to_string()
}

/// HS2-23G0Z8: whether this hook is a main-session tool call that may read its worker's lost
/// claims before the tool runs. A subagent's tool call (`agent_id`) does not: context it adds
/// reaches the subagent, not the session that holds the claim. Question tools belong to the
/// session lifecycle and print their own answer.
pub fn asks_for_claim_notices(input: &Value) -> bool {
    input.get("hook_event_name").and_then(Value::as_str) == Some("PreToolUse")
        && session_hook_event(input).is_none()
        && input.get("agent_id").is_none_or(Value::is_null)
        && input
            .get("session_id")
            .and_then(Value::as_str)
            .is_some_and(|session| !session.is_empty())
}

/// HS2-23G0Z8: the model context a tool-boundary hook adds from the server's
/// `{claim_conflicts: [{message, ...}]}` reply, or `None` when nothing was lost.
pub fn claim_notice_context(reply: &Value) -> Option<String> {
    let messages: Vec<&str> = reply
        .get("claim_conflicts")?
        .as_array()?
        .iter()
        .filter_map(|notice| notice.get("message").and_then(Value::as_str))
        .filter(|message| !message.trim().is_empty())
        .collect();
    (!messages.is_empty()).then(|| messages.join("\n\n"))
}

/// HS2-23G0Z8: `PreToolUse` output that adds `context` for the model before the tool runs and
/// decides nothing, so the provider's own permission flow and the tool call continue unchanged.
/// Claude Code and Codex share this shape.
pub fn tool_boundary_context_json(context: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "additionalContext": context,
        }
    })
}

/// Render a [`HookDecision`] as the legacy/headless PreToolUse hook output.
pub fn hook_decision_json(decision: HookDecision) -> Value {
    let (word, reason) = match decision {
        HookDecision::Allow => ("allow", "approved via the Hot Sheet permission bridge"),
        HookDecision::Deny => ("deny", "denied via the Hot Sheet permission bridge"),
        HookDecision::Ask => ("ask", "Hot Sheet is not governing this run"),
    };
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": word,
            "permissionDecisionReason": reason,
        }
    })
}

/// Answer an interactive Claude question with the exact original tool input and the user's
/// responses. Claude requires both `allow` and `updatedInput` for this tool.
pub fn question_answer_json(tool_input: &Value, answers: &Value) -> Option<Value> {
    let questions = tool_input.get("questions")?.as_array()?;
    let answers = answers.as_object()?;
    if questions.is_empty()
        || questions.iter().any(|question| {
            question
                .get("question")
                .and_then(Value::as_str)
                .is_none_or(|text| !answers.get(text).is_some_and(Value::is_string))
        })
    {
        return None;
    }
    let mut updated = tool_input.as_object()?.clone();
    updated.insert("answers".into(), Value::Object(answers.clone()));
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
            "updatedInput": updated,
        }
    }))
}

/// Render a decision for the native interactive `PermissionRequest` hook shared by Claude
/// Code and Codex. Unlike `PreToolUse`, this event uses a nested permission-result object.
pub fn permission_request_decision_json(decision: HookDecision) -> Option<Value> {
    let decision = match decision {
        HookDecision::Allow => json!({"behavior":"allow"}),
        HookDecision::Deny => json!({
            "behavior":"deny",
            "message":"denied via the Hot Sheet permission bridge",
        }),
        HookDecision::Ask => return None,
    };
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision,
        }
    }))
}

/// Parse the server's `POST /permissions/ask` reply (`{"decision":"allow"|"deny"}`) into a
/// [`HookDecision`]. Anything unexpected is treated as `Deny` (the safe default).
pub fn decision_from_server(reply: &Value) -> HookDecision {
    match reply.get("decision").and_then(Value::as_str) {
        Some("allow") => HookDecision::Allow,
        _ => HookDecision::Deny,
    }
}

/// Whether a Claude turn report was refused only because the server knows no AI session for
/// the terminal, as after a server restart (HS2-SSMDQ1). The hook then re-sends its
/// `SessionStart` report and retries. A different session's plain conflict never matches.
pub fn claude_turn_needs_reconnect(status: u16, body: &str) -> bool {
    status == 409
        && serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|reply| reply.get("code").and_then(Value::as_str).map(str::to_owned))
            .as_deref()
            == Some("claude_session_not_connected")
}

/// How long one question poll asks the server to hold the request while nobody has
/// answered (HS2-6D7454). An idle wait costs one request per this interval.
pub const QUESTION_LONG_POLL: Duration = Duration::from_secs(25);
/// The header a server that held a question poll sets on its `204` (HS2-6D7454). A `204`
/// without it comes from an older server that answers at once, so the hook backs off.
pub const QUESTION_LONG_POLL_HEADER: &str = "x-hotsheet-long-poll";
/// The first and the largest delay between an older server's immediate `204` replies.
const OLD_SERVER_DELAY: (Duration, Duration) = (Duration::from_millis(350), Duration::from_secs(2));
/// The first and the largest delay before reconnecting after a failed request, and how
/// many consecutive failures return Claude to its native prompt.
const RECONNECT_DELAY: (Duration, Duration) = (Duration::from_millis(250), Duration::from_secs(2));
const RECONNECT_ATTEMPTS: u32 = 4;

/// One reply to a question poll (HS2-6D7454).
#[derive(Debug, Clone, PartialEq)]
pub enum QuestionPoll {
    /// The person answered in Hot Sheet.
    Answered(Value),
    /// The person chose to answer in the terminal, or the reply was unreadable.
    Native,
    /// No answer yet. `held` when the server held the request for the long poll.
    Waiting { held: bool },
    /// The server refused the poll: the question is no longer active.
    Gone,
    /// No reply: the server is unreachable, reset the connection, or timed out.
    Unreachable,
}

/// How a question wait ended (HS2-6D7454).
#[derive(Debug, Clone, PartialEq)]
pub enum QuestionWaitEnd {
    /// Print these answers for Claude.
    Answered(Value),
    /// Claude shows its own prompt; nothing to clear.
    Native,
    /// Claude shows its own prompt; clear the notice if the server can still be reached.
    Abandoned,
    /// Nobody answered before the hook's budget ran out.
    TimedOut,
}

/// The reconnect policy of one question wait (HS2-6D7454): a held poll is renewed at once,
/// an older server's immediate replies back off to [`OLD_SERVER_DELAY`]'s bound, and a
/// failed request reconnects with bounded backoff before giving up. The answer stays on the
/// server until the question resolves, so a poll whose reply was lost replays it.
#[derive(Debug)]
struct QuestionWait {
    old_server_delay: Duration,
    failures: u32,
}

impl QuestionWait {
    fn new() -> Self {
        Self {
            old_server_delay: OLD_SERVER_DELAY.0,
            failures: 0,
        }
    }

    /// The end of the wait, or how long to wait before the next poll.
    fn next(&mut self, poll: QuestionPoll) -> Result<QuestionWaitEnd, Duration> {
        if poll != QuestionPoll::Unreachable {
            self.failures = 0;
        }
        match poll {
            QuestionPoll::Answered(answers) => Ok(QuestionWaitEnd::Answered(answers)),
            QuestionPoll::Native => Ok(QuestionWaitEnd::Native),
            QuestionPoll::Gone => Ok(QuestionWaitEnd::Abandoned),
            QuestionPoll::Waiting { held: true } => {
                self.old_server_delay = OLD_SERVER_DELAY.0;
                Err(Duration::ZERO)
            }
            QuestionPoll::Waiting { held: false } => {
                let delay = self.old_server_delay;
                self.old_server_delay = (delay * 2).min(OLD_SERVER_DELAY.1);
                Err(delay)
            }
            QuestionPoll::Unreachable => {
                self.failures += 1;
                if self.failures > RECONNECT_ATTEMPTS {
                    return Ok(QuestionWaitEnd::Abandoned);
                }
                Err((RECONNECT_DELAY.0 * 2u32.pow(self.failures - 1)).min(RECONNECT_DELAY.1))
            }
        }
    }
}

/// Wait for the answer to a question asked in a Hot Sheet terminal (HS2-6D7454): `poll`
/// makes one long poll, `sleep` waits between polls, and `elapsed` is the time spent so far,
/// checked against `budget` before each poll. Never a fixed-interval poll: a long-poll
/// server holds each request for [`QUESTION_LONG_POLL`].
pub fn wait_for_question_answer(
    budget: Duration,
    mut poll: impl FnMut() -> QuestionPoll,
    mut sleep: impl FnMut(Duration),
    elapsed: impl Fn() -> Duration,
) -> QuestionWaitEnd {
    let mut wait = QuestionWait::new();
    while elapsed() < budget {
        match wait.next(poll()) {
            Ok(end) => return end,
            Err(delay) if delay.is_zero() => {}
            Err(delay) => sleep(delay),
        }
    }
    QuestionWaitEnd::TimedOut
}

/// The part of a Claude tool hook the server needs to narrate an interactive terminal
/// session's activity (HS2-5YCGH5), or `None` for a hook that is not narrated this way. Only a
/// `PreToolUse` is: turn boundaries are narrated by the server from the `claude-turn` report the
/// hook already sends, and question hooks belong to the session lifecycle. Only the fields
/// `hotsheet_ticketing::activity::claude_activity` reads leave the hook: the event, session,
/// tool name, sub-agent parent, and the tool input's command and path. File contents, edit
/// strings, and patches never do.
pub fn claude_activity_payload(input: &Value) -> Option<Value> {
    let event = input.get("hook_event_name").and_then(Value::as_str)?;
    if event != "PreToolUse" || session_hook_event(input).is_some() {
        return None;
    }
    let session = input
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|session| !session.is_empty())?;
    let mut hook = serde_json::Map::new();
    hook.insert("hook_event_name".into(), event.into());
    hook.insert("session_id".into(), session.into());
    for key in ["tool_name", "parent_tool_use_id"] {
        if let Some(value) = input.get(key).and_then(Value::as_str) {
            hook.insert(key.into(), value.into());
        }
    }
    let mut tool_input = serde_json::Map::new();
    for key in ["command", "file_path", "path"] {
        if let Some(value) = input
            .get("tool_input")
            .and_then(|tool| tool.get(key))
            .and_then(Value::as_str)
        {
            tool_input.insert(key.into(), value.into());
        }
    }
    if !tool_input.is_empty() {
        hook.insert("tool_input".into(), Value::Object(tool_input));
    }
    Some(serde_json::json!({ "session_id": session, "hook": hook }))
}

/// What a Claude subagent hook reports as progress for its checkout's store (HS2-X0ZSZ8), or
/// `None` for any other hook. `SubagentStart` and `SubagentStop` mark a subagent (including a
/// background agent) starting and finishing; a `PreToolUse` that carries the subagent's
/// `agent_id` is one of its tool calls, the heartbeat between them. The server resolves the
/// store from `cwd`, so a session started outside a Hot Sheet terminal reports too. Only
/// identifiers leave the hook: the event, session, agent id and type, and the working
/// directory. Tool input, transcript paths and the subagent's last message never do.
pub fn subagent_progress_payload(input: &Value) -> Option<Value> {
    let text = |key: &str| {
        input
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let agent_id = text("agent_id");
    let event = match text("hook_event_name")? {
        "SubagentStart" => "start",
        "SubagentStop" => "stop",
        "PreToolUse" if agent_id.is_some() => "tool",
        _ => return None,
    };
    let mut payload = json!({
        "event": event,
        "session_id": text("session_id")?,
        "cwd": text("cwd")?,
    });
    for (key, value) in [("agent_id", agent_id), ("agent_type", text("agent_type"))] {
        if let Some(value) = value {
            payload[key] = value.into();
        }
    }
    Some(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Run a question wait on a virtual clock: each reply in `replies` takes its duration,
    /// and sleeps advance the clock. Returns the end, the number of polls, and every sleep.
    fn virtual_wait(
        budget: Duration,
        mut replies: impl FnMut(usize) -> (QuestionPoll, Duration),
    ) -> (QuestionWaitEnd, usize, Vec<Duration>) {
        let clock = Cell::new(Duration::ZERO);
        let polls = Cell::new(0);
        let sleeps = RefCell::new(Vec::new());
        let end = wait_for_question_answer(
            budget,
            || {
                let (reply, took) = replies(polls.get());
                polls.set(polls.get() + 1);
                clock.set(clock.get() + took);
                reply
            },
            |delay| {
                sleeps.borrow_mut().push(delay);
                clock.set(clock.get() + delay);
            },
            || clock.get(),
        );
        (end, polls.get(), sleeps.into_inner())
    }

    #[test]
    fn hs2_6d7454_an_idle_question_wait_costs_one_request_per_long_poll() {
        // A long-poll server holds each request: an hour of waiting is 144 requests, not
        // the ~10,000 of the old 350 ms poll, and the hook never sleeps between them.
        let held = QuestionPoll::Waiting { held: true };
        let hour = Duration::from_secs(3600);
        let (end, polls, sleeps) = virtual_wait(hour, |_| (held.clone(), QUESTION_LONG_POLL));
        assert_eq!(end, QuestionWaitEnd::TimedOut);
        assert_eq!(polls, 144);
        assert!(sleeps.is_empty());
        // The answer arrives during a held poll: it ends the wait at once.
        let answers = json!({"First?": "A"});
        let (end, polls, _) = virtual_wait(hour, |index| {
            if index < 3 {
                (held.clone(), QUESTION_LONG_POLL)
            } else {
                (
                    QuestionPoll::Answered(answers.clone()),
                    Duration::from_secs(4),
                )
            }
        });
        assert_eq!(end, QuestionWaitEnd::Answered(answers));
        assert_eq!(polls, 4);
    }

    #[test]
    fn hs2_6d7454_an_older_server_without_long_poll_is_polled_with_bounded_backoff() {
        // An older server ignores `wait_ms` and answers at once: back off to 2 s, so a minute
        // costs at most ~33 requests instead of ~171.
        let (end, polls, sleeps) = virtual_wait(Duration::from_secs(60), |_| {
            (QuestionPoll::Waiting { held: false }, Duration::ZERO)
        });
        assert_eq!(end, QuestionWaitEnd::TimedOut);
        let ms = |ms| Duration::from_millis(ms);
        assert_eq!(
            sleeps[..5],
            [ms(350), ms(700), ms(1400), ms(2000), ms(2000)]
        );
        assert!(sleeps.iter().all(|delay| *delay <= ms(2000)));
        assert!(polls <= 33, "{polls} polls in a minute");
        // A held poll after an older reply (a server upgrade) resets the backoff.
        let (_, _, sleeps) = virtual_wait(Duration::from_secs(60), |index| match index {
            0 | 1 => (QuestionPoll::Waiting { held: false }, Duration::ZERO),
            2 => (QuestionPoll::Waiting { held: true }, QUESTION_LONG_POLL),
            3 => (QuestionPoll::Waiting { held: false }, Duration::ZERO),
            _ => (QuestionPoll::Native, Duration::ZERO),
        });
        assert_eq!(sleeps, [ms(350), ms(700), ms(350)]);
    }

    #[test]
    fn hs2_6d7454_a_lost_connection_reconnects_with_bounded_backoff_then_gives_up() {
        let ms = |ms| Duration::from_millis(ms);
        let day = Duration::from_secs(86_400);
        // Two failed requests, then the server is back: its stored answer is replayed.
        let answers = json!({"Q?": "yes"});
        let (end, polls, sleeps) = virtual_wait(day, |index| match index {
            0 => (QuestionPoll::Waiting { held: true }, QUESTION_LONG_POLL),
            1 | 2 => (QuestionPoll::Unreachable, Duration::ZERO),
            _ => (QuestionPoll::Answered(answers.clone()), Duration::ZERO),
        });
        assert_eq!(end, QuestionWaitEnd::Answered(answers));
        assert_eq!((polls, sleeps), (4, vec![ms(250), ms(500)]));
        // A success resets the count; five consecutive failures return Claude to its prompt.
        let (end, polls, sleeps) = virtual_wait(day, |index| match index {
            0 | 1 => (QuestionPoll::Unreachable, Duration::ZERO),
            2 => (QuestionPoll::Waiting { held: true }, QUESTION_LONG_POLL),
            _ => (QuestionPoll::Unreachable, Duration::ZERO),
        });
        assert_eq!(end, QuestionWaitEnd::Abandoned);
        assert_eq!(polls, 8);
        assert_eq!(
            sleeps,
            [ms(250), ms(500), ms(250), ms(500), ms(1000), ms(2000)]
        );
        // The question is gone, or the person answers in the terminal.
        let gone = virtual_wait(day, |_| (QuestionPoll::Gone, Duration::ZERO));
        assert_eq!((gone.0, gone.1), (QuestionWaitEnd::Abandoned, 1));
        let native = virtual_wait(day, |_| (QuestionPoll::Native, Duration::ZERO));
        assert_eq!((native.0, native.1), (QuestionWaitEnd::Native, 1));
        // No budget: no request.
        let none = virtual_wait(Duration::ZERO, |_| unreachable!());
        assert_eq!((none.0, none.1), (QuestionWaitEnd::TimedOut, 0));
    }

    #[test]
    fn hs2_x0zsz8_subagent_hooks_map_to_progress_without_content() {
        // The documented SubagentStop payload: only identifiers are forwarded.
        let stop = json!({
            "session_id": "abc123", "transcript_path": "/p/abc123.jsonl", "cwd": "/work/app",
            "permission_mode": "default", "hook_event_name": "SubagentStop",
            "stop_hook_active": false, "agent_id": "def456", "agent_type": "Explore",
            "agent_transcript_path": "/p/abc123/subagents/agent-def456.jsonl",
            "last_assistant_message": "private analysis text",
        });
        assert_eq!(
            subagent_progress_payload(&stop),
            Some(json!({
                "event": "stop", "session_id": "abc123", "cwd": "/work/app",
                "agent_id": "def456", "agent_type": "Explore",
            }))
        );
        let start = json!({
            "session_id": "abc123", "transcript_path": "/p/abc123.jsonl", "cwd": "/work/app",
            "hook_event_name": "SubagentStart", "agent_id": "agent-abc123",
            "agent_type": "general-purpose",
        });
        assert_eq!(subagent_progress_payload(&start).unwrap()["event"], "start");
        // A subagent's tool call carries its agent id; its input never leaves the hook.
        let tool = json!({
            "session_id": "abc123", "cwd": "/work/app", "hook_event_name": "PreToolUse",
            "tool_name": "Bash", "tool_input": {"command": "cat secrets"}, "agent_id": "def456",
        });
        let payload = subagent_progress_payload(&tool).unwrap();
        assert_eq!(payload["event"], "tool");
        assert!(!payload.to_string().contains("secrets"));
        // The main conversation's tool calls and other events are not subagent progress.
        for input in [
            json!({"session_id": "s", "cwd": "/w", "hook_event_name": "PreToolUse",
                   "tool_name": "Bash", "agent_id": " "}),
            json!({"session_id": "s", "cwd": "/w", "hook_event_name": "PreToolUse",
                   "tool_name": "Bash"}),
            json!({"session_id": "s", "cwd": "/w", "hook_event_name": "Stop"}),
            json!({"session_id": "s", "cwd": "/w", "hook_event_name": "PostToolUse",
                   "agent_id": "a"}),
            // Without a session or a directory there is nothing to attribute.
            json!({"cwd": "/w", "hook_event_name": "SubagentStop"}),
            json!({"session_id": "s", "hook_event_name": "SubagentStart"}),
            Value::Null,
        ] {
            assert_eq!(subagent_progress_payload(&input), None, "{input}");
        }
        // Subagent events are neither session lifecycle nor permission events, so a Hot
        // Sheet terminal never mistakes SubagentStop for the session's own Stop.
        assert_eq!(session_hook_event(&stop), None);
        assert_eq!(permission_hook_event(&stop), PermissionHookEvent::Other);
        assert_eq!(claude_activity_payload(&stop), None);
    }

    #[test]
    fn hs2_ssmdq1_only_an_unconnected_terminal_asks_the_hook_to_reconnect() {
        let not_connected = r#"{"error":"x","code":"claude_session_not_connected"}"#;
        assert!(claude_turn_needs_reconnect(409, not_connected));
        assert!(!claude_turn_needs_reconnect(
            409,
            r#"{"error":"Claude terminal session changed"}"#
        ));
        assert!(!claude_turn_needs_reconnect(400, not_connected));
        assert!(!claude_turn_needs_reconnect(409, "not json"));
    }

    #[test]
    fn maps_question_tool_lifecycle_without_touching_other_pre_tool_events() {
        let question = json!({
            "hook_event_name": "PreToolUse", "tool_name": "AskUserQuestion",
            "tool_use_id": "tool-1",
            "tool_input": { "questions": [{ "question": "Which direction?" }] },
        });
        assert_eq!(
            session_hook_event(&question),
            Some(SessionHookEvent::QuestionAsked {
                question: "Which direction?".into(),
                tool_use_id: "tool-1".into(),
                questions: json!([{ "question": "Which direction?" }]),
            })
        );
        assert_eq!(
            session_hook_event(&json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash" })),
            None
        );
        for event in ["PostToolUse", "PostToolUseFailure"] {
            assert_eq!(
                session_hook_event(
                    &json!({ "hook_event_name": event, "tool_name": "AskUserQuestion", "tool_use_id": "tool-1" })
                ),
                Some(SessionHookEvent::QuestionResolved {
                    tool_use_id: "tool-1".into()
                })
            );
        }
    }

    #[test]
    fn question_answer_preserves_all_original_inputs_and_requires_every_answer() {
        let input = json!({"questions": [{"question":"First?"}, {"question":"Second?","multiSelect":true} ], "metadata":"keep"});
        let answers = json!({"First?":"A", "Second?":"B, C"});
        let output = question_answer_json(&input, &answers).unwrap();
        assert_eq!(output["hookSpecificOutput"]["permissionDecision"], "allow");
        assert_eq!(
            output["hookSpecificOutput"]["updatedInput"]["questions"],
            input["questions"]
        );
        assert_eq!(
            output["hookSpecificOutput"]["updatedInput"]["metadata"],
            "keep"
        );
        assert_eq!(
            output["hookSpecificOutput"]["updatedInput"]["answers"],
            answers
        );
        assert!(question_answer_json(&input, &json!({"First?":"A"})).is_none());
    }

    #[test]
    fn maps_bash_and_edit_inputs_to_tool_action() {
        let bash = json!({ "tool_name": "Bash", "tool_input": { "command": "rm -rf build" } });
        assert_eq!(
            hook_tool_action(&bash),
            ("Bash".into(), "rm -rf build".into())
        );
        let edit = json!({ "tool_name": "Edit", "tool_input": { "file_path": "src/main.rs" } });
        assert_eq!(
            hook_tool_action(&edit),
            ("Edit".into(), "src/main.rs".into())
        );
        // Missing pieces degrade to empty, never panic.
        assert_eq!(hook_tool_action(&json!({})), (String::new(), String::new()));

        // MCP/local-function arguments have no standard path field. Keep their complete
        // deterministic JSON payload so Always rules and repeated prompts still match.
        let mcp = json!({
            "tool_name": "mcp__github__create_issue",
            "tool_input": { "repo": "small-tale/hotsheet2", "title": "Retry me" }
        });
        assert_eq!(
            hook_tool_action(&mcp),
            (
                "mcp__github__create_issue".into(),
                r#"{"repo":"small-tale/hotsheet2","title":"Retry me"}"#.into()
            )
        );
    }

    #[test]
    fn distinguishes_real_permission_requests_from_pre_tool_observation() {
        assert_eq!(
            permission_hook_event(&json!({"hook_event_name":"PermissionRequest"})),
            PermissionHookEvent::PermissionRequest
        );
        assert_eq!(
            permission_hook_event(&json!({"hook_event_name":"PreToolUse"})),
            PermissionHookEvent::PreToolUse
        );
        assert_eq!(
            permission_hook_event(&json!({})),
            PermissionHookEvent::Other
        );
        assert!(should_bridge_permission(
            PermissionHookEvent::PermissionRequest,
            false
        ));
        assert!(!should_bridge_permission(
            PermissionHookEvent::PreToolUse,
            false
        ));
        assert!(should_bridge_permission(
            PermissionHookEvent::PreToolUse,
            true
        ));
        assert_eq!(
            permission_terminal_id(PermissionHookEvent::PermissionRequest, Some("terminal-7")),
            Some("terminal-7")
        );
        assert_eq!(
            permission_terminal_id(PermissionHookEvent::PreToolUse, Some("terminal-7")),
            None
        );
        assert_eq!(
            permission_terminal_id(PermissionHookEvent::PermissionRequest, Some("")),
            None
        );
        assert_eq!(
            permission_terminal_id(PermissionHookEvent::PermissionRequest, None),
            None
        );
    }

    #[test]
    fn classifies_halting_errors_and_resumed_prompts() {
        assert_eq!(
            session_hook_event(&json!({
                "hook_event_name": "StopFailure",
                "error_type": "overloaded",
                "error_message": "Selected model is at capacity. Please try a different model.",
            })),
            Some(SessionHookEvent::Halted {
                error_type: "overloaded".into(),
                message: "Selected model is at capacity. Please try a different model.".into(),
            })
        );
        assert_eq!(
            session_hook_event(&json!({
                "hook_event_name": "StopFailure",
                "error": "rate_limit",
                "error_details": "429 Too Many Requests",
                "last_assistant_message": "API Error: Rate limit reached",
            })),
            Some(SessionHookEvent::Halted {
                error_type: "rate_limit".into(),
                message: "API Error: Rate limit reached".into(),
            })
        );
        // Missing or blank fields fall back instead of reporting an empty halt.
        assert_eq!(
            session_hook_event(&json!({ "hook_event_name": "StopFailure", "error_type": " " })),
            Some(SessionHookEvent::Halted {
                error_type: "unknown".into(),
                message: "The AI session could not complete its response. You can try again."
                    .into(),
            })
        );
        assert_eq!(
            session_hook_event(&json!({ "hook_event_name": "UserPromptSubmit", "prompt": "go" })),
            Some(SessionHookEvent::Resumed)
        );
        assert_eq!(
            session_hook_event(
                &json!({ "hook_event_name": "Stop", "last_assistant_message": "Done." })
            ),
            Some(SessionHookEvent::Resumed)
        );
        // Session start and end report the terminal's connection to Hot Sheet (HS2-EV1XK3).
        assert_eq!(
            session_hook_event(&json!({ "hook_event_name": "SessionStart", "source": "startup" })),
            Some(SessionHookEvent::Connected)
        );
        assert_eq!(
            session_hook_event(&json!({ "hook_event_name": "SessionEnd", "reason": "exit" })),
            Some(SessionHookEvent::Disconnected)
        );
        assert_eq!(
            permission_hook_event(&json!({ "hook_event_name": "SessionStart" })),
            PermissionHookEvent::Other
        );
        // Permission and unrelated events are not session events, and vice versa.
        assert_eq!(
            session_hook_event(&json!({ "hook_event_name": "PermissionRequest" })),
            None
        );
        assert_eq!(session_hook_event(&json!({})), None);
        assert_eq!(
            permission_hook_event(&json!({ "hook_event_name": "StopFailure" })),
            PermissionHookEvent::Other
        );
    }

    /// HS2-4J7WCV: under the shared Codex app-server the inherited terminal id is another
    /// tab's and is dropped; under the hook's own Codex TUI it is kept.
    #[test]
    fn a_hook_under_a_shared_app_server_reports_no_terminal() {
        use hotsheet_plugins::SharedMcpHost;
        use hotsheet_plugins::shared_host::hosted_by_shared_host;
        let hosts = [SharedMcpHost {
            program: "codex".into(),
            subcommand: "app-server".into(),
        }];
        let under = |chain: &[&str]| {
            let chain: Vec<String> = chain.iter().map(|c| (*c).to_owned()).collect();
            trusted_terminal_id(Some("codex-tab-a".into()), || {
                hosted_by_shared_host(&chain, &hosts)
            })
        };
        let wrapper = "/synthetic/tools/sh -c hotsheet-cli permission-hook --agent codex";
        assert_eq!(
            under(&[
                wrapper,
                "/u/.codex/bin/codex app-server --listen unix:// --managed-daemon"
            ]),
            None
        );
        assert_eq!(
            under(&[wrapper, "codex --no-daemon"]).as_deref(),
            Some("codex-tab-a")
        );
        assert_eq!(
            under(&[
                wrapper,
                "codex --no-daemon --model gpt-6-astra --config model_reasoning_effort=\"high\""
            ])
            .as_deref(),
            Some("codex-tab-a")
        );
        // No terminal id, or an empty one: nothing to trust and no ancestry read.
        assert_eq!(trusted_terminal_id(None, || panic!("not consulted")), None);
        assert_eq!(
            trusted_terminal_id(Some(String::new()), || panic!("not consulted")),
            None
        );
    }

    #[test]
    fn hs2_hsfvhc_a_shared_host_hook_names_no_inherited_project() {
        assert_eq!(
            permission_project(Some("checkout:a".into()), false),
            "checkout:a"
        );
        assert_eq!(permission_project(None, false), "");
        // The daemon's environment belongs to whichever session started it.
        assert_eq!(permission_project(Some("checkout:a".into()), true), "");
    }

    #[test]
    fn connection_defaults_when_absent() {
        assert_eq!(hook_connection(&json!({ "session_id": "s-1" })), "s-1");
        assert_eq!(hook_connection(&json!({})), "interactive-hook");
    }

    #[test]
    fn decision_json_uses_claude_pretooluse_shape() {
        let v = hook_decision_json(HookDecision::Allow);
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "allow");
        assert_eq!(
            hook_decision_json(HookDecision::Deny)["hookSpecificOutput"]["permissionDecision"],
            "deny"
        );
        assert_eq!(
            hook_decision_json(HookDecision::Ask)["hookSpecificOutput"]["permissionDecision"],
            "ask"
        );
    }

    #[test]
    fn permission_request_decision_uses_the_shared_native_result_shape() {
        let allow = permission_request_decision_json(HookDecision::Allow).unwrap();
        assert_eq!(
            allow["hookSpecificOutput"]["hookEventName"],
            "PermissionRequest"
        );
        assert_eq!(allow["hookSpecificOutput"]["decision"]["behavior"], "allow");
        let deny = permission_request_decision_json(HookDecision::Deny).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert!(deny["hookSpecificOutput"]["decision"]["message"].is_string());
        assert_eq!(permission_request_decision_json(HookDecision::Ask), None);
    }

    #[test]
    fn server_reply_maps_to_decision() {
        assert_eq!(
            decision_from_server(&json!({ "decision": "allow" })),
            HookDecision::Allow
        );
        assert_eq!(
            decision_from_server(&json!({ "decision": "deny" })),
            HookDecision::Deny
        );
        // Garbage → deny (safe).
        assert_eq!(decision_from_server(&json!({})), HookDecision::Deny);
    }

    #[test]
    fn repeated_permission_requests_are_stateless_and_keep_native_fallbacks() {
        let input = json!({
            "hook_event_name": "PermissionRequest",
            "session_id": "thread-1",
            "tool_name": "Bash",
            "tool_input": { "command": "git push" }
        });
        for reply in [
            json!({"decision":"allow"}),
            json!({"decision":"deny"}),
            json!({"decision":"allow"}),
        ] {
            let decision = decision_from_server(&reply);
            assert!(permission_request_decision_json(decision).is_some());
            assert_eq!(hook_tool_action(&input).1, "git push");
        }
        assert_eq!(
            permission_request_decision_json(HookDecision::Ask),
            None,
            "a hook transport failure emits no decision so the native prompt retries"
        );
    }

    #[test]
    fn hs2_5ycgh5_claude_activity_payload_keeps_only_narrated_fields() {
        let edit = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s-1",
            "tool_name": "Write",
            "transcript_path": "/tmp/t.jsonl",
            "tool_input": { "file_path": "src/a.rs", "content": "secret body", "old_string": "x" },
        });
        assert_eq!(
            super::claude_activity_payload(&edit).unwrap(),
            serde_json::json!({
                "session_id": "s-1",
                "hook": {
                    "hook_event_name": "PreToolUse",
                    "session_id": "s-1",
                    "tool_name": "Write",
                    "tool_input": { "file_path": "src/a.rs" },
                },
            })
        );
        // Turn boundaries come from the server's `claude-turn` handling; other hooks and a
        // question (part of the session lifecycle) are not narrated here; no session, no report.
        let question = serde_json::json!({
            "hook_event_name": "PreToolUse", "session_id": "s", "tool_name": "AskUserQuestion",
            "tool_use_id": "t1", "tool_input": { "questions": [] },
        });
        assert_eq!(
            super::claude_activity_payload(&question).is_none(),
            super::session_hook_event(&question).is_some()
        );
        for event in [
            "UserPromptSubmit",
            "Stop",
            "PermissionRequest",
            "PostToolUse",
            "SessionStart",
            "StopFailure",
        ] {
            assert!(
                super::claude_activity_payload(
                    &serde_json::json!({ "hook_event_name": event, "session_id": "s" })
                )
                .is_none()
            );
        }
        assert!(
            super::claude_activity_payload(
                &serde_json::json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash" })
            )
            .is_none()
        );
    }

    #[test]
    fn hs2_23g0z8_only_a_main_session_tool_call_reads_lost_claims() {
        let tool = json!({"hook_event_name": "PreToolUse", "session_id": "s", "tool_name": "Bash"});
        assert!(super::asks_for_claim_notices(&tool));
        let mut subagent = tool.clone();
        subagent["agent_id"] = json!("agent-1");
        assert!(
            !super::asks_for_claim_notices(&subagent),
            "a subagent's context is not the session's"
        );
        let mut null_agent = tool.clone();
        null_agent["agent_id"] = Value::Null;
        assert!(super::asks_for_claim_notices(&null_agent));
        let question = json!({"hook_event_name": "PreToolUse", "session_id": "s",
            "tool_name": "AskUserQuestion", "tool_input": {"questions": []}});
        assert!(
            !super::asks_for_claim_notices(&question),
            "the question hook prints its own answer"
        );
        for event in [
            "PermissionRequest",
            "PostToolUse",
            "UserPromptSubmit",
            "Stop",
        ] {
            assert!(!super::asks_for_claim_notices(
                &json!({"hook_event_name": event, "session_id": "s", "tool_name": "Bash"})
            ));
        }
        assert!(!super::asks_for_claim_notices(
            &json!({"hook_event_name": "PreToolUse", "session_id": "", "tool_name": "Bash"})
        ));
        assert!(!super::asks_for_claim_notices(
            &json!({"hook_event_name": "PreToolUse", "tool_name": "Bash"})
        ));
    }

    #[test]
    fn hs2_23g0z8_lost_claims_become_context_and_never_a_decision() {
        assert_eq!(super::claim_notice_context(&json!({})), None);
        assert_eq!(
            super::claim_notice_context(&json!({"claim_conflicts": []})),
            None
        );
        assert_eq!(
            super::claim_notice_context(&json!({"claim_conflicts": [{"message": "  "}]})),
            None
        );
        let reply = json!({"claim_conflicts": [
            {"slug": "HS-1", "message": "Hot Sheet: your claim on HS-1 was lost."},
            {"slug": "HS-2"},
            {"slug": "HS-3", "message": "Hot Sheet: your claim on HS-3 was lost."},
        ]});
        let context = super::claim_notice_context(&reply).unwrap();
        assert_eq!(
            context,
            "Hot Sheet: your claim on HS-1 was lost.\n\nHot Sheet: your claim on HS-3 was lost."
        );
        let output = super::tool_boundary_context_json(&context);
        assert_eq!(
            output,
            json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "additionalContext": context,
            }})
        );
        let specific = output["hookSpecificOutput"].as_object().unwrap();
        for key in [
            "permissionDecision",
            "permissionDecisionReason",
            "updatedInput",
        ] {
            assert!(
                !specific.contains_key(key),
                "{key}: the tool call continues unchanged"
            );
        }
        assert!(output.get("continue").is_none() && output.get("decision").is_none());
    }
}
