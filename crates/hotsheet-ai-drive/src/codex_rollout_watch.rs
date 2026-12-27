//! Halt detection and per-response usage for an interactive Codex TUI from its own session
//! rollout (HS2-CYHAWB, `docs/05` §5.7, `docs/14`).
//!
//! Hot Sheet launches its Codex terminals with `--no-daemon` (HS2-4J7WCV), so each TUI hosts
//! its thread in process and nothing else can subscribe to it. The thread's host does append
//! every turn to `CODEX_HOME/sessions/YYYY/MM/DD/rollout-<time>-<session>.jsonl`, and that
//! file is per session by construction: its name and its `session_meta.id` are the session id
//! the TUI's `SessionStart` hook reports. This module follows that file through filesystem
//! change notifications and turns the records appended after the session was
//! reported into [`RolloutSignal`]s.
//!
//! Observed on codex-tui 0.166.0 (record shapes only; no content was copied):
//!
//! - `event_msg` `task_started {turn_id}` opens a turn.
//! - `event_msg` `task_complete {turn_id, error?: {codex_error_info, message}}` closes it. A
//!   turn that ended on an error Codex did not retry carries `error`; a retried transient error
//!   writes nothing. `turn_aborted` (a user interrupt) is not a failure.
//! - `turn_context {turn_id, model}` names the turn's model.
//! - `token_usage_record {response_id, turn_id, usage {input_tokens, output_tokens}}` counts one
//!   model response; `input_tokens` already includes its cached subset.
//! - `event_msg` `item_completed {item {type: AgentMessage, id, delivery: "async", questions:
//!   [{title, options: [string]}]}}` is a question the agent asked through its
//!   `request_user_input_async` tool (HS2-D0QTGB). The turn keeps running; the TUI lists it under
//!   queued follow-up inputs until the user answers.
//! - `event_msg` `item_completed {item {type: UserMessage}}` is user input reaching the session,
//!   which answers or supersedes an asked question.
//! - `event_msg` `item_completed {item {type: CommandExecution, command: [string]}}`,
//!   `{type: FileChange, changes: {<path>: {type, unified_diff | content}}}`, and
//!   `{type: McpToolCall, server, tool}` (codex-tui 0.167.2) are narrated as activity
//!   (HS2-WH40WD): only the command line, the changed paths, and the tool's server and name are
//!   read; diffs, contents, output, and arguments are skipped unread.
//!
//! Codex keeps the rollout open and appends to it. FSEvents reports such a file's change only
//! when it is closed, so on macOS the rollout itself is followed per write through a kqueue
//! vnode registration (HS2-TWE913). Windows also reports changes to a file held open only
//! after the writer closes, so its active rollout gets one local read per second (HS2-WAAKXQ).
//! Directory waits and other platforms use the shared `hotsheet_jobs::watch::PathWatcher`
//! (HS2-654VBY); no wake issues a network request.
//!
//! - `event_msg` `token_count {info?: {last_token_usage {total_tokens}, model_context_window?}}`
//!   is the session's latest context reading (codex 0.166.0 and 0.172.0 rollout fixtures;
//!   HS2-1F2YAB): the last response's total is the active context, beside the model's window
//!   when Codex reports it. A record without `info` (rate limits only) carries no reading.
//!
//! A subagent's own rollout is followed beside this one for its usage only
//! ([`crate::codex_subagent_rollouts`], HS2-R3Y8Z7): while the rollout is followed,
//! `sessions/` stays watched recursively and, on macOS, each child file gets a kqueue
//! registration of its own.
//!
//! Only those numeric and identifying fields, and an asked question's titles and option labels,
//! are parsed. Prompts, tool calls, and agent output in the same file are skipped unread by the
//! typed parser and never logged. The rollout is an
//! observed local format, not a public contract: an unrecognized or unverified record fails
//! closed (no signal).

use crate::codex_subagent_rollouts::SubagentRollouts;
use crate::readers::UsageReaders;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// What an appended rollout record means for the terminal running the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RolloutSignal {
    /// A turn ended on an error Codex will not retry; the session waits for the user.
    Halted { error_type: String, message: String },
    /// A new turn started, so an earlier halt is over.
    Resumed,
    /// One model response's numeric usage.
    Usage(ResponseUsage),
    /// The session's latest context reading (HS2-1F2YAB).
    Context(ContextReading),
    /// The agent asked the user a question it waits on asynchronously (HS2-D0QTGB).
    Question(AskedQuestion),
    /// User input reached the session, answering or superseding an asked question.
    UserInput,
    /// A completed command, file change, or MCP tool call, or a turn that ended normally, as an
    /// item `hotsheet_ticketing::activity::codex_activity` maps (HS2-WH40WD). Only metadata is
    /// projected: the command line, changed paths, the tool's server and name.
    Activity(serde_json::Value),
}

/// A question the agent asked, bounded like a Claude `AskUserQuestion` (HS2-D0QTGB).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedQuestion {
    /// The rollout item id, unique per question within the session.
    pub id: String,
    /// The verified rollout record's own time, stable when the session is replayed.
    pub at: OffsetDateTime,
    /// One to [`MAX_QUESTIONS`] questions, each with its offered option labels.
    pub questions: Vec<AskedPrompt>,
    /// The verified rollout identifies a Codex release that parses native text replies.
    pub structured_reply: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AskedPrompt {
    pub title: String,
    #[serde(default)]
    pub options: Vec<String>,
}

/// The most questions one prompt carries, matching Claude's `AskUserQuestion`.
pub const MAX_QUESTIONS: usize = 4;
const MAX_TITLE_CHARS: usize = 500;
const MAX_OPTIONS: usize = 8;
const MAX_OPTION_CHARS: usize = 200;

/// The latest active context of a Codex session, from a `token_count` record (HS2-1F2YAB).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextReading {
    /// The record's own timestamp, in milliseconds since the Unix epoch.
    pub observed_at_ms: u64,
    /// The last response's total tokens: the context the next turn starts from.
    pub used_tokens: u64,
    /// The model's context window, only when Codex reports it.
    pub context_window_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct TokenCountEvent {
    #[serde(default)]
    info: Option<TokenCountInfo>,
}

#[derive(Deserialize)]
struct TokenCountInfo {
    #[serde(default)]
    last_token_usage: Option<LastTokenUsage>,
    #[serde(default)]
    model_context_window: Option<u64>,
}

#[derive(Deserialize)]
struct LastTokenUsage {
    total_tokens: u64,
}

/// The numeric usage of one Codex model response, keyed for deduplication by `response_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseUsage {
    pub response_id: String,
    pub model: Option<String>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// The cached subset of `tokens_in` (HS2-ZBP3G1).
    pub cache_read_in: u64,
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    payload: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct EventPayload {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    error: Option<TurnError>,
}

#[derive(Deserialize)]
struct CompletedItem {
    item: ItemRecord,
}

#[derive(Deserialize)]
struct ItemRecord {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    delivery: Option<String>,
    #[serde(default)]
    questions: Option<Vec<AskedPrompt>>,
    /// A `CommandExecution`'s command: an argument list (codex 0.167) or a string.
    #[serde(default)]
    command: Option<serde_json::Value>,
    /// A finished `CommandExecution`'s exit code, so narration can say a run passed or failed.
    #[serde(default, alias = "exitCode")]
    exit_code: Option<i64>,
    /// A `FileChange`'s changes: a map keyed by path (codex 0.167) or a list of `{path}`.
    #[serde(default)]
    changes: Option<serde_json::Value>,
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    tool: Option<String>,
}

#[derive(Deserialize)]
struct TurnError {
    #[serde(default)]
    codex_error_info: Option<serde_json::Value>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize)]
struct TurnContext {
    turn_id: String,
    model: String,
}

#[derive(Deserialize)]
struct TokenRecord {
    response_id: String,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    root_turn_id: Option<String>,
    usage: TokenCounts,
}

#[derive(Deserialize)]
struct TokenCounts {
    input_tokens: u64,
    output_tokens: u64,
    #[serde(default)]
    cached_input_tokens: u64,
}

/// What a rollout reader learned from the records it already read (HS2-K6GW4E). The host
/// keeps it with the reader's cursor and sends both with each read, so a read served by
/// the `ai_drive` plugin keeps no state there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RolloutState {
    /// The rollout named this session first.
    pub verified: bool,
    /// The verified rollout's Codex release parses native question replies.
    pub structured_question_replies: bool,
    /// Each turn's model, by turn id.
    pub models: HashMap<String, String>,
}

/// What one read of a rollout found (HS2-K6GW4E).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RolloutRead {
    /// The signals of the complete records read, in file order.
    pub signals: Vec<RolloutSignal>,
    /// The next cursor: the end of the last complete record read.
    pub offset: u64,
    pub state: RolloutState,
}

/// An incremental reader of one session's rollout. Records timestamped before `live_after`
/// (the moment the session reported, so earlier turns of a resumed session) only teach it
/// the turns' models; they never halt, resume, or count usage.
pub struct RolloutReader {
    session: String,
    live_after: OffsetDateTime,
    state: RolloutState,
    offset: u64,
}

impl RolloutReader {
    pub fn new(session: &str, live_after: OffsetDateTime) -> Self {
        Self {
            session: session.to_owned(),
            live_after,
            state: RolloutState::default(),
            offset: 0,
        }
    }

    /// The end of the last complete record read: a file of exactly this length has nothing
    /// new to read (HS2-R3Y8Z7).
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Classify one complete JSONL record.
    pub fn feed_line(&mut self, line: &str) -> Option<RolloutSignal> {
        classify_rollout_line(&mut self.state, &self.session, self.live_after, line)
    }

    /// Read what was appended to `path` since the last call. A trailing record without its
    /// newline waits for the next call; a file that shrank (replaced) is read again from the
    /// start.
    pub fn read_appended(&mut self, path: &Path) -> io::Result<Vec<RolloutSignal>> {
        self.read_appended_with(&UsageReaders::native(), path)
    }

    /// [`Self::read_appended`], with the records read by `readers`: in process, or by the
    /// approved `ai_drive` plugin (HS2-K6GW4E). The reader keeps its cursor and state, so
    /// either gives the same signals.
    pub fn read_appended_with(
        &mut self,
        readers: &UsageReaders,
        path: &Path,
    ) -> io::Result<Vec<RolloutSignal>> {
        let read = readers.read_codex_rollout(
            path,
            &self.session,
            self.live_after,
            self.offset,
            &self.state,
        )?;
        self.offset = read.offset;
        self.state = read.state;
        Ok(read.signals)
    }
}

/// Read the complete records of `path` after byte `offset` and classify them for `session`
/// (HS2-K6GW4E): the tool-specific half of [`RolloutReader::read_appended`], served in
/// process or by the `ai_drive` plugin. A file shorter than `offset` (replaced) is read
/// from its start and must name its session again; the turn models it taught stay known.
pub fn read_rollout_signals(
    path: &Path,
    session: &str,
    live_after: OffsetDateTime,
    offset: u64,
    state: RolloutState,
) -> io::Result<RolloutRead> {
    let mut read = RolloutRead {
        signals: Vec::new(),
        offset,
        state,
    };
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len < read.offset {
        read.offset = 0;
        read.state.verified = false;
        read.state.structured_question_replies = false;
    }
    file.seek(SeekFrom::Start(read.offset))?;
    let mut bytes = Vec::new();
    file.take(len - read.offset).read_to_end(&mut bytes)?;
    let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') else {
        return Ok(read);
    };
    for line in bytes[..=end].split(|byte| *byte == b'\n') {
        if let Ok(line) = std::str::from_utf8(line)
            && !line.trim().is_empty()
            && let Some(signal) = classify_rollout_line(&mut read.state, session, live_after, line)
        {
            read.signals.push(signal);
        }
    }
    read.offset += end as u64 + 1;
    Ok(read)
}

/// Classify one complete JSONL record of `session`'s rollout.
pub fn classify_rollout_line(
    state: &mut RolloutState,
    session: &str,
    live_after: OffsetDateTime,
    line: &str,
) -> Option<RolloutSignal> {
    let line: Line = serde_json::from_str(line).ok()?;
    let payload = line.payload?;
    if line.kind == "session_meta" {
        // A rollout names its own session first; anything else is not this session's file.
        // HS2-R3Y8Z7: a subagent's (or forked) rollout then copies its parent's history,
        // starting with the parent's `session_meta`; once verified, a meta naming another
        // thread is that copy and changes nothing. The session's own meta again (a resume
        // by a newer release) decides the release anew.
        let names_session = payload.get("id").and_then(serde_json::Value::as_str) == Some(session);
        if state.verified && !names_session {
            return None;
        }
        state.verified = names_session;
        state.structured_question_replies = state.verified
            && payload
                .get("cli_version")
                .and_then(serde_json::Value::as_str)
                .is_some_and(crate::session_push::supports_codex_question_reply);
        return None;
    }
    if !state.verified {
        return None;
    }
    if line.kind == "turn_context" {
        let context: TurnContext = serde_json::from_value(payload).ok()?;
        if valid_token(&context.model) && context.turn_id.len() <= 128 {
            state.models.insert(context.turn_id, context.model);
        }
        return None;
    }
    let at = line
        .timestamp
        .as_deref()
        .and_then(|value| OffsetDateTime::parse(value, &Rfc3339).ok())
        .filter(|at| *at >= live_after)?;
    match line.kind.as_str() {
        "event_msg" => {
            let event: EventPayload = serde_json::from_value(payload.clone()).ok()?;
            match event.kind.as_str() {
                "task_started" => Some(RolloutSignal::Resumed),
                // A turn that ended without an error closes its narration (HS2-WH40WD).
                "task_complete" => Some(event.error.map_or_else(
                    || RolloutSignal::Activity(serde_json::json!({ "type": "turn_end" })),
                    halted,
                )),
                "item_completed" => {
                    let completed: CompletedItem = serde_json::from_value(payload).ok()?;
                    item_signal(completed.item, state.structured_question_replies, at)
                }
                "token_count" => {
                    let info = serde_json::from_value::<TokenCountEvent>(payload)
                        .ok()?
                        .info?;
                    let used_tokens = info.last_token_usage?.total_tokens;
                    let observed_at_ms =
                        u64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()?;
                    (used_tokens > 0 && observed_at_ms > 0).then(|| {
                        RolloutSignal::Context(ContextReading {
                            observed_at_ms,
                            used_tokens,
                            context_window_tokens: info
                                .model_context_window
                                .filter(|window| *window > 0),
                        })
                    })
                }
                _ => None,
            }
        }
        "token_usage_record" => {
            let record: TokenRecord = serde_json::from_value(payload).ok()?;
            if !valid_token(&record.response_id)
                || (record.usage.input_tokens == 0 && record.usage.output_tokens == 0)
            {
                return None;
            }
            let model = [record.turn_id.as_ref(), record.root_turn_id.as_ref()]
                .into_iter()
                .flatten()
                .find_map(|turn| state.models.get(turn).cloned());
            Some(RolloutSignal::Usage(ResponseUsage {
                response_id: record.response_id,
                model,
                tokens_in: record.usage.input_tokens,
                tokens_out: record.usage.output_tokens,
                cache_read_in: record.usage.cached_input_tokens,
            }))
        }
        _ => None,
    }
}

fn valid_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._/".contains(&byte))
}

/// The signal of a completed rollout item: an asked question or user input (HS2-D0QTGB). A
/// question with no usable title, too many questions, or an unsafe id fails closed.
fn item_signal(
    item: ItemRecord,
    structured_reply: bool,
    at: OffsetDateTime,
) -> Option<RolloutSignal> {
    match item.kind.as_str() {
        "UserMessage" => Some(RolloutSignal::UserInput),
        "AgentMessage" if item.delivery.as_deref() == Some("async") => {
            let id = item.id.filter(|id| valid_token(id))?;
            let questions = item.questions?;
            if questions.is_empty() || questions.len() > MAX_QUESTIONS {
                return None;
            }
            let questions = questions
                .into_iter()
                .map(|prompt| {
                    let title = bounded(&prompt.title, MAX_TITLE_CHARS);
                    (!title.is_empty()).then(|| AskedPrompt {
                        title,
                        options: prompt
                            .options
                            .iter()
                            .map(|option| bounded(option, MAX_OPTION_CHARS))
                            .filter(|option| !option.is_empty())
                            .take(MAX_OPTIONS)
                            .collect(),
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(RolloutSignal::Question(AskedQuestion {
                id,
                at,
                questions,
                structured_reply,
            }))
        }
        "CommandExecution" | "commandExecution" => {
            let command = match item.command? {
                serde_json::Value::String(command) => command,
                // Quote each argument, so `["/bin/zsh", "-lc", "cd x && npm test"]` stays one
                // readable shell line and the announcer can unwrap the script (HS2-RKYCTP).
                serde_json::Value::Array(parts) => parts
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(shell_quote)
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => return None,
            };
            let command = bounded(&command, MAX_COMMAND_CHARS);
            let exit_code = item.exit_code;
            (!command.is_empty()).then(|| {
                let mut activity =
                    serde_json::json!({ "type": "commandExecution", "command": command });
                if let Some(code) = exit_code {
                    activity["exitCode"] = code.into();
                }
                RolloutSignal::Activity(activity)
            })
        }
        "FileChange" | "fileChange" => {
            let paths: Vec<String> = match item.changes? {
                serde_json::Value::Object(changes) => changes.keys().cloned().collect(),
                serde_json::Value::Array(changes) => changes
                    .iter()
                    .filter_map(|change| change.get("path")?.as_str().map(str::to_owned))
                    .collect(),
                _ => return None,
            };
            let changes: Vec<serde_json::Value> = paths
                .iter()
                .map(|path| bounded(path, MAX_PATH_CHARS))
                .filter(|path| !path.is_empty())
                .take(MAX_CHANGED_PATHS)
                .map(|path| serde_json::json!({ "path": path }))
                .collect();
            (!changes.is_empty()).then(|| {
                RolloutSignal::Activity(
                    serde_json::json!({ "type": "fileChange", "changes": changes }),
                )
            })
        }
        "McpToolCall" | "mcpToolCall" => {
            let tool = item.tool.map(|tool| bounded(&tool, MAX_TITLE_CHARS))?;
            let server = item.server.map(|server| bounded(&server, MAX_TITLE_CHARS));
            (!tool.is_empty()).then(|| {
                RolloutSignal::Activity(
                    serde_json::json!({ "type": "mcpToolCall", "tool": tool, "server": server }),
                )
            })
        }
        _ => None,
    }
}

/// The longest command line narrated from a rollout (HS2-WH40WD).
const MAX_COMMAND_CHARS: usize = 400;
/// The longest changed path narrated from a rollout.
const MAX_PATH_CHARS: usize = 400;
/// The most changed paths one file change narrates.
const MAX_CHANGED_PATHS: usize = 50;

/// One argv element as POSIX shell text: plain words as is, anything else single-quoted.
fn shell_quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

fn bounded(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

/// A [`RolloutSignal::Halted`] from a rollout `task_complete.error`.
fn halted(error: TurnError) -> RolloutSignal {
    let error_type = error
        .codex_error_info
        .as_ref()
        .and_then(|info| match info {
            // Unit variants serialize as a string; data-carrying ones as `{variant: {...}}`.
            serde_json::Value::String(kind) => Some(kind.clone()),
            serde_json::Value::Object(map) => map.keys().next().cloned(),
            _ => None,
        })
        .filter(|kind| !kind.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());
    let message = error
        .message
        .as_deref()
        .map(readable_error_message)
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| "The Codex turn failed. You can try again.".to_owned());
    RolloutSignal::Halted {
        error_type,
        message,
    }
}

/// Codex passes a provider's error body through as the message; show its inner `message`.
fn readable_error_message(message: &str) -> String {
    let trimmed = message.trim();
    serde_json::from_str::<serde_json::Value>(trimmed)
        .ok()
        .and_then(|body| {
            body.pointer("/error/message")
                .or_else(|| body.get("message"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| trimmed.to_owned())
}

/// A live follow of one session's rollout. Dropping it stops the watcher thread.
pub struct RolloutWatch {
    wake: Sender<Wake>,
    stopped: Arc<AtomicBool>,
}

enum Wake {
    Changed,
    Stop,
}

impl Drop for RolloutWatch {
    fn drop(&mut self) {
        // The flag stops a read already in progress from reporting after the drop.
        self.stopped.store(true, Ordering::SeqCst);
        let _ = self.wake.send(Wake::Stop); // the receiver may be gone; nothing to tell
    }
}

/// How long after a new subscription the watcher reads once more, in case its notification
/// stream started after a write it should have reported. One read per subscription change,
/// never a repeating timer.
const STREAM_SETTLE: Duration = Duration::from_secs(3);

/// Windows can delay a directory change event until the writer closes. Bound the fallback to
/// one local read of the active rollout per second; the watch thread and timer stop together.
#[cfg(windows)]
const WINDOWS_APPEND_CHECK: Duration = Duration::from_secs(1);

/// What the watcher currently subscribes to while it waits for, then follows, the rollout.
#[derive(PartialEq)]
enum Target {
    Home,
    Sessions,
    Rollout(PathBuf),
}

/// Follow `session`'s rollout under `codex_home` and call `on_signals` from a background
/// thread with each batch of signals, in file order. The file may not exist yet: Codex
/// creates it with the session's first turn, so the watcher waits on `sessions/` (or on the
/// home until `sessions/` appears) and then watches the file itself. Wakes come from
/// filesystem notifications, plus one settle read per subscription change. Windows checks
/// only the active rollout locally while Codex may still hold it open.
pub fn watch_rollout(
    codex_home: &Path,
    session: &str,
    live_after: OffsetDateTime,
    on_signals: impl FnMut(Vec<RolloutSignal>) + Send + 'static,
) -> io::Result<RolloutWatch> {
    watch_rollout_with(
        codex_home,
        session,
        live_after,
        UsageReaders::native(),
        on_signals,
    )
}

/// [`watch_rollout`], with each wake's records read by `readers` (HS2-K6GW4E). The watcher
/// itself (its notification stream, kqueue registration and settle reads) stays here in
/// the host either way.
pub fn watch_rollout_with(
    codex_home: &Path,
    session: &str,
    live_after: OffsetDateTime,
    readers: UsageReaders,
    mut on_signals: impl FnMut(Vec<RolloutSignal>) + Send + 'static,
) -> io::Result<RolloutWatch> {
    use hotsheet_jobs::watch::{BackgroundWatcher, Delivery, EventKind, RecursiveMode};
    if !codex_home.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no Codex home at {}", codex_home.display()),
        ));
    }
    let (wake, woken) = channel();
    let notify_wake = wake.clone();
    let handler = move |event: Delivery| {
        // Our own reads must not wake us again.
        if event.is_ok_and(|event| !matches!(event.kind, EventKind::Access(_))) {
            let _ = notify_wake.send(Wake::Changed); // the receiver may be gone; nothing to tell
        }
    };
    let mut handler = Some(handler);
    // HS2-F6F42W: the stream going live (or a refused start, while it is retried) is a read
    // of its own, since changes made before it were not reported.
    let status_wake = wake.clone();
    let status = move |_| {
        let _ = status_wake.send(Wake::Changed); // the receiver may be gone; nothing to tell
    };
    let mut status = Some(status);
    // FSEvents reports resolved paths (`/private/var/...`); a symlinked home would otherwise
    // have its notifications filtered out as foreign.
    let home = hotsheet_sync::paths::canonicalize(codex_home)?;
    let sessions = home.join("sessions");
    let mut reader = RolloutReader::new(session, live_after);
    // HS2-R3Y8Z7: the session's subagents write rollouts of their own beside it.
    let mut subagents = SubagentRollouts::new(&sessions, session, live_after);
    let session = session.to_owned();
    // HS2-Y4PJFR: what the rollout already holds needs no subscription; read it first.
    let existing = (home.clone(), session.clone());
    // Subscribe to the narrowest existing target, so a change that happens between this
    // subscription and the first read is still delivered. HS2-654VBY: the watcher starts
    // with its first target, and moving to the next one is one change (one event-stream
    // restart on macOS) rather than an unwatch and a watch.
    // HS2-F6F42W: starting and moving the stream happen on the shared watcher's own thread,
    // so neither waits here (a restart took up to 19 s on a loaded Mac).
    // HS2-R3Y8Z7: while following the rollout, `sessions/` stays watched too, so a subagent's
    // new rollout (and, where notifications report them, its appends) wakes the follow.
    let paths_of = {
        let (home, sessions) = (home.clone(), sessions.clone());
        move |target: &Target| -> Vec<(PathBuf, RecursiveMode)> {
            match target {
                Target::Home => vec![(home.clone(), RecursiveMode::NonRecursive)],
                Target::Sessions => vec![(sessions.clone(), RecursiveMode::Recursive)],
                Target::Rollout(path) => vec![
                    (path.clone(), RecursiveMode::NonRecursive),
                    (sessions.clone(), RecursiveMode::Recursive),
                ],
            }
        }
    };
    let mut subscribe = move |watcher: &mut Option<BackgroundWatcher>,
                              current: &mut Option<Target>| {
        let next = match hotsheet_ticketing::metrics::codex_work::find_rollout(&home, &session)? {
            Some(path) => Target::Rollout(path),
            None if sessions.is_dir() => Target::Sessions,
            None => Target::Home,
        };
        if current.as_ref() != Some(&next) {
            let wanted = paths_of(&next);
            match (watcher.as_mut(), handler.take(), status.take()) {
                (Some(watcher), _, _) => {
                    let had = current.as_ref().map(&paths_of).unwrap_or_default();
                    let removed: Vec<&Path> = had
                        .iter()
                        .filter(|(path, _)| !wanted.iter().any(|(want, _)| want == path))
                        .map(|(path, _)| path.as_path())
                        .collect();
                    let added: Vec<(&Path, RecursiveMode)> = wanted
                        .iter()
                        .filter(|(path, _)| !had.iter().any(|(old, _)| old == path))
                        .map(|(path, mode)| (path.as_path(), *mode))
                        .collect();
                    watcher.change(&removed, &added);
                }
                (None, Some(handler), Some(status)) => {
                    let paths: Vec<(&Path, RecursiveMode)> = wanted
                        .iter()
                        .map(|(path, mode)| (path.as_path(), *mode))
                        .collect();
                    *watcher = Some(BackgroundWatcher::start(&paths, handler, status));
                }
                _ => return Err(io::Error::other("watcher could not start")),
            }
            *current = Some(next);
            return io::Result::Ok(true);
        }
        io::Result::Ok(false)
    };
    let stopped = Arc::new(AtomicBool::new(false));
    let thread_stopped = stopped.clone();
    // FSEvents reports a change to a file Codex keeps open only when it closes, so on macOS the
    // rollout itself is followed per write through kqueue (HS2-TWE913).
    #[cfg(target_os = "macos")]
    let append_wake = wake.clone();
    // Starting a native stream (FSEventStreamStart) can take seconds under load, so even the
    // first subscription happens on the watcher's own thread, off the hook's request path.
    // Detached on purpose (HS2-GSW2AA): it returns on `Wake::Stop`, the `stopped` flag, or its
    // wake channel disconnecting.
    std::thread::spawn(move || {
        let mut watcher: Option<BackgroundWatcher> = None;
        let mut current = None;
        let mut settle_at: Option<Instant> = None;
        #[cfg(target_os = "macos")]
        let mut _appends: Option<hotsheet_aitools::vnode_watch::VnodeWatch> = None;
        // HS2-R3Y8Z7: each subagent rollout Codex holds open is followed per write too.
        #[cfg(target_os = "macos")]
        let mut child_appends: HashMap<PathBuf, hotsheet_aitools::vnode_watch::VnodeWatch> =
            HashMap::new();
        // The session's own appended signals and its subagents' usage. Most wakes after
        // HS2-R3Y8Z7 are other sessions' writes under `sessions/`, so an unchanged rollout
        // needs no read.
        let read = |reader: &mut RolloutReader,
                    subagents: &mut SubagentRollouts,
                    path: &Path|
         -> io::Result<Vec<RolloutSignal>> {
            let unchanged = std::fs::metadata(path)?.len() == reader.offset();
            let own = if unchanged {
                Vec::new()
            } else {
                reader.read_appended_with(&readers, path)?
            };
            // The subagents' usage goes first: it was written before this wake, so it is
            // recorded before a turn boundary or halt read in the same wake applies
            // (HS2-8G979N) and takes the turn it ran in.
            let mut signals = subagents.read_usage(&readers, path);
            signals.extend(own);
            Ok(signals)
        };
        // Starting a native stream can take seconds under load, so signals already written
        // are delivered before it starts rather than after. The reader keeps its offset, so
        // the read after subscribing returns only what was appended since.
        if let Ok(Some(path)) =
            hotsheet_ticketing::metrics::codex_work::find_rollout(&existing.0, &existing.1)
        {
            let read = read(&mut reader, &mut subagents, &path);
            #[cfg(target_os = "macos")]
            follow_child_appends(&subagents, &mut child_appends, &append_wake);
            match read {
                Ok(_) if thread_stopped.load(Ordering::SeqCst) => return,
                Ok(signals) if !signals.is_empty() => on_signals(signals),
                Ok(_) => {}
                Err(_) => return,
            }
        }
        loop {
            // A home that vanished or cannot be watched ends the watch; the terminal keeps
            // its last known state. A new subscription looks again at once, and once more
            // when its stream has had time to start, because a change made before the
            // stream was live is never reported to it.
            if !matches!(current, Some(Target::Rollout(_))) {
                match subscribe(&mut watcher, &mut current) {
                    Err(_) => return,
                    Ok(true) => {
                        #[cfg(target_os = "macos")]
                        if let Some(Target::Rollout(path)) = &current {
                            let wake = append_wake.clone();
                            // Without it the FSEvents subscription still reports closes.
                            _appends =
                                hotsheet_aitools::vnode_watch::VnodeWatch::start(path, move || {
                                    let _ = wake.send(Wake::Changed); // the receiver may be gone; nothing to tell
                                })
                                .ok();
                        }
                        settle_at = Some(Instant::now() + STREAM_SETTLE);
                        continue;
                    }
                    Ok(false) => {}
                }
            }
            if let Some(Target::Rollout(path)) = &current {
                let read = read(&mut reader, &mut subagents, path);
                #[cfg(target_os = "macos")]
                follow_child_appends(&subagents, &mut child_appends, &append_wake);
                match read {
                    Ok(_) if thread_stopped.load(Ordering::SeqCst) => return,
                    Ok(signals) if !signals.is_empty() => on_signals(signals),
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
            // HS2-F6F42W: until the stream is live nothing reports a change, so read again at
            // the re-check interval (local files only).
            if let Some(pending) = watcher.as_ref().and_then(BackgroundWatcher::recheck) {
                let due = Instant::now() + pending;
                settle_at = Some(settle_at.map_or(due, |at| at.min(due)));
            }
            let next = match settle_at {
                Some(deadline) => {
                    match woken.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                        Err(RecvTimeoutError::Timeout) => {
                            settle_at = None;
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                        Ok(next) => Ok(next),
                    }
                }
                None => {
                    #[cfg(windows)]
                    {
                        if matches!(current, Some(Target::Rollout(_))) {
                            match woken.recv_timeout(WINDOWS_APPEND_CHECK) {
                                Err(RecvTimeoutError::Timeout) => continue,
                                Err(RecvTimeoutError::Disconnected) => return,
                                Ok(next) => Ok(next),
                            }
                        } else {
                            woken.recv()
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        woken.recv()
                    }
                }
            };
            match next {
                Ok(Wake::Changed) => {
                    // One read covers a burst of notifications.
                    while let Ok(next) = woken.try_recv() {
                        if matches!(next, Wake::Stop) {
                            return;
                        }
                    }
                }
                Ok(Wake::Stop) | Err(_) => return,
            }
        }
    });
    Ok(RolloutWatch { wake, stopped })
}

/// Follow each subagent rollout Codex holds open per write, as the session's own (HS2-R3Y8Z7,
/// HS2-TWE913). Without it the `sessions/` subscription still reports closes.
#[cfg(target_os = "macos")]
fn follow_child_appends(
    subagents: &SubagentRollouts,
    appends: &mut HashMap<PathBuf, hotsheet_aitools::vnode_watch::VnodeWatch>,
    wake: &Sender<Wake>,
) {
    for child in subagents.paths() {
        if appends.contains_key(child) {
            continue;
        }
        let wake = wake.clone();
        if let Ok(watch) = hotsheet_aitools::vnode_watch::VnodeWatch::start(child, move || {
            let _ = wake.send(Wake::Changed); // the receiver may be gone; nothing to tell
        }) {
            appends.insert(child.to_owned(), watch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use std::sync::mpsc::Receiver;

    const SESSION: &str = "00000000-0000-7000-8000-0000000000c1";

    fn at(value: &str) -> OffsetDateTime {
        OffsetDateTime::parse(value, &Rfc3339).unwrap()
    }

    fn meta(session: &str) -> String {
        json!({"timestamp":"2026-11-05T00:00:00.000Z","type":"session_meta","payload":{"id":session,"session_id":session,"originator":"codex-tui","source":"cli"}}).to_string()
    }

    fn started(ts: &str, turn: &str) -> String {
        json!({"timestamp":ts,"type":"event_msg","payload":{"type":"task_started","turn_id":turn,"root_turn_id":turn}}).to_string()
    }

    fn context(ts: &str, turn: &str, model: &str) -> String {
        json!({"timestamp":ts,"type":"turn_context","payload":{"turn_id":turn,"root_turn_id":turn,"model":model,"effort":"high"}}).to_string()
    }

    fn usage(ts: &str, turn: &str, response: &str, input: u64, output: u64) -> String {
        json!({"timestamp":ts,"type":"token_usage_record","payload":{"response_id":response,"turn_id":turn,"root_turn_id":turn,"session_id":SESSION,"thread_id":SESSION,"usage":{"input_tokens":input,"cached_input_tokens":0,"output_tokens":output,"reasoning_output_tokens":0,"total_tokens":input+output}}}).to_string()
    }

    fn complete(ts: &str, turn: &str, error: Option<serde_json::Value>) -> String {
        let mut payload =
            json!({"type":"task_complete","turn_id":turn,"last_agent_message":"synthetic"});
        if let Some(error) = error {
            payload["error"] = error;
        }
        json!({"timestamp":ts,"type":"event_msg","payload":payload}).to_string()
    }

    #[test]
    fn hs2_zbp3g1_a_response_keeps_its_cached_input_subset() {
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T01:00:00Z"));
        let line = json!({"timestamp":"2026-11-05T01:00:03.000Z","type":"token_usage_record","payload":{"response_id":"resp_c","turn_id":"t1","root_turn_id":"t1","usage":{"input_tokens":1200,"cached_input_tokens":900,"output_tokens":40}}}).to_string();
        for prior in [
            meta(SESSION),
            context("2026-11-05T01:00:01.000Z", "t1", "gpt-synthetic"),
        ] {
            reader.feed_line(&prior);
        }
        let signal = std::iter::once(started("2026-11-05T01:00:01.100Z", "t1"))
            .chain(std::iter::once(line))
            .filter_map(|line| reader.feed_line(&line))
            .find(|signal| matches!(signal, RolloutSignal::Usage(_)));
        let Some(RolloutSignal::Usage(usage)) = signal else {
            panic!("expected a usage signal, got {signal:?}");
        };
        assert_eq!(
            (usage.tokens_in, usage.cache_read_in, usage.tokens_out),
            (1200, 900, 40),
            "input keeps its cached subset; the live rate subtracts it"
        );
    }

    #[test]
    fn hs2_cyhawb_live_turns_resume_count_usage_and_halt_on_a_failed_completion() {
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T01:00:00Z"));
        let lines = [
            meta(SESSION),
            context("2026-11-05T01:00:01.000Z", "t1", "gpt-synthetic"),
            started("2026-11-05T01:00:01.100Z", "t1"),
            json!({"timestamp":"2026-11-05T01:00:02.000Z","type":"response_item","payload":{"type":"message","content":"private prompt"}}).to_string(),
            usage("2026-11-05T01:00:03.000Z", "t1", "resp_1", 1200, 40),
            usage("2026-11-05T01:00:03.500Z", "t1", "resp_0", 0, 0),
            complete("2026-11-05T01:00:04.000Z", "t1", None),
            started("2026-11-05T01:01:00.000Z", "t2"),
            complete(
                "2026-11-05T01:01:05.000Z",
                "t2",
                Some(json!({"codex_error_info":"server_overloaded","message":"{\"error\":{\"message\":\"Synthetic overload.\"}}"})),
            ),
        ];
        let signals: Vec<_> = lines
            .iter()
            .filter_map(|line| reader.feed_line(line))
            .collect();
        assert_eq!(
            signals,
            [
                RolloutSignal::Resumed,
                RolloutSignal::Usage(ResponseUsage {
                    response_id: "resp_1".into(),
                    model: Some("gpt-synthetic".into()),
                    tokens_in: 1200,
                    tokens_out: 40,
                    cache_read_in: 0,
                }),
                // A normal completion closes the turn's narration (HS2-WH40WD).
                RolloutSignal::Activity(json!({ "type": "turn_end" })),
                RolloutSignal::Resumed,
                RolloutSignal::Halted {
                    error_type: "server_overloaded".into(),
                    message: "Synthetic overload.".into(),
                },
            ]
        );
    }

    #[test]
    fn hs2_cyhawb_records_before_the_report_and_unverified_files_signal_nothing() {
        // A resumed session's earlier turns predate the report: they teach the model only.
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T02:00:00Z"));
        assert_eq!(reader.feed_line(&meta(SESSION)), None);
        assert_eq!(
            reader.feed_line(&context("2026-11-05T01:00:00Z", "old", "gpt-old")),
            None
        );
        assert_eq!(
            reader.feed_line(&started("2026-11-05T01:00:01Z", "old")),
            None
        );
        assert_eq!(
            reader.feed_line(&complete(
                "2026-11-05T01:00:02Z",
                "old",
                Some(json!({"codex_error_info":"other","message":"stale"}))
            )),
            None
        );
        assert_eq!(
            reader.feed_line(&usage("2026-11-05T01:00:02Z", "old", "resp_old", 5, 5)),
            None
        );
        // A live response of the old turn still knows its model.
        assert!(matches!(
            reader.feed_line(&usage("2026-11-05T02:00:01Z", "old", "resp_new", 5, 5)),
            Some(RolloutSignal::Usage(ResponseUsage { model: Some(ref model), .. })) if model == "gpt-old"
        ));
        // Missing or malformed timestamps fail closed.
        let undated = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"x"}});
        assert_eq!(reader.feed_line(&undated.to_string()), None);

        let mut other = RolloutReader::new(SESSION, at("2026-11-05T00:00:00Z"));
        assert_eq!(
            other.feed_line(&meta("00000000-0000-7000-8000-0000000000ff")),
            None
        );
        assert_eq!(other.feed_line(&started("2026-11-05T01:00:00Z", "t")), None);
        assert_eq!(
            other.feed_line(&usage("2026-11-05T01:00:00Z", "t", "r", 1, 1)),
            None
        );
        let mut headless = RolloutReader::new(SESSION, at("2026-11-05T00:00:00Z"));
        assert_eq!(
            headless.feed_line(&started("2026-11-05T01:00:00Z", "t")),
            None
        );
    }

    #[test]
    fn hs2_cyhawb_interrupts_retries_and_untyped_errors_are_classified_safely() {
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T00:00:00Z"));
        reader.feed_line(&meta(SESSION));
        let aborted = json!({"timestamp":"2026-11-05T01:00:00Z","type":"event_msg","payload":{"type":"turn_aborted","reason":"interrupted","turn_id":"t"}});
        assert_eq!(reader.feed_line(&aborted.to_string()), None);
        let null_error = json!({"timestamp":"2026-11-05T01:00:00Z","type":"event_msg","payload":{"type":"task_complete","turn_id":"t","error":null}});
        // A null error is a normal completion, which ends the turn's narration (HS2-WH40WD).
        assert_eq!(
            reader.feed_line(&null_error.to_string()),
            Some(RolloutSignal::Activity(json!({ "type": "turn_end" })))
        );
        assert_eq!(
            reader.feed_line(&complete(
                "2026-11-05T01:00:01Z",
                "t",
                Some(json!({"codex_error_info":{"usage_limit_exceeded":{"resets_at":1}},"message":"Limit."}))
            )),
            Some(RolloutSignal::Halted {
                error_type: "usage_limit_exceeded".into(),
                message: "Limit.".into()
            })
        );
        // HS2-2BAVAM: the request-rate limit arrives as a unit variant, unchanged.
        assert_eq!(
            reader.feed_line(&complete(
                "2026-11-05T01:00:01Z",
                "t",
                Some(json!({"codex_error_info":"rate_limit_exceeded","message":"Rate limit reached."}))
            )),
            Some(RolloutSignal::Halted {
                error_type: "rate_limit_exceeded".into(),
                message: "Rate limit reached.".into()
            })
        );
        assert_eq!(
            reader.feed_line(&complete("2026-11-05T01:00:02Z", "t", Some(json!({})))),
            Some(RolloutSignal::Halted {
                error_type: "unknown".into(),
                message: "The Codex turn failed. You can try again.".into()
            })
        );
        assert_eq!(reader.feed_line("not json"), None);
        let bad_response = usage("2026-11-05T01:00:03Z", "t", "bad id with spaces", 1, 1);
        assert_eq!(reader.feed_line(&bad_response), None);
    }

    fn completed(ts: &str, item: serde_json::Value) -> String {
        json!({"timestamp":ts,"type":"event_msg","payload":{"type":"item_completed","thread_id":SESSION,"turn_id":"t","item":item,"started_at_ms":1,"completed_at_ms":2}}).to_string()
    }

    #[test]
    fn hs2_vetyka_rollout_enables_structured_answers_for_known_releases() {
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T01:00:00Z"));
        let question = completed(
            "2026-11-05T01:00:01Z",
            json!({"type":"AgentMessage","id":"item_q1","delivery":"async",
                "questions":[{"title":"Synthetic answer?"}]}),
        );
        for (version, supported) in [
            (Some("0.177.0"), true),
            (Some("0.178.0"), true),
            (Some("0.177.0-alpha.1"), false),
            (Some("0.171.0"), false),
            (None, false),
        ] {
            reader.feed_line(
                &json!({"type":"session_meta","payload":{"id":SESSION,"cli_version":version}})
                    .to_string(),
            );
            let Some(RolloutSignal::Question(asked)) = reader.feed_line(&question) else {
                panic!("expected a question for {version:?}");
            };
            assert_eq!(asked.structured_reply, supported, "{version:?}");
        }
        // HS2-R3Y8Z7: a later meta naming another thread is copied ancestor history (a
        // subagent's or forked rollout); it keeps the verification and the release.
        reader.feed_line(
            &json!({"type":"session_meta","payload":{"id":"other","cli_version":"0.177.0"}})
                .to_string(),
        );
        assert!(matches!(
            reader.feed_line(&question),
            Some(RolloutSignal::Question(asked)) if !asked.structured_reply
        ));
        // A file whose first meta names another thread stays unverified until a meta
        // names the session.
        let mut foreign = RolloutReader::new(SESSION, at("2026-11-05T01:00:00Z"));
        for id in ["other", SESSION] {
            foreign.feed_line(
                &json!({"type":"session_meta","payload":{"id":id,"cli_version":"0.177.0"}})
                    .to_string(),
            );
        }
        assert!(
            foreign.feed_line(&question).is_some(),
            "its own meta verifies"
        );
        let mut foreign = RolloutReader::new(SESSION, at("2026-11-05T01:00:00Z"));
        foreign.feed_line(
            &json!({"type":"session_meta","payload":{"id":"other","cli_version":"0.177.0"}})
                .to_string(),
        );
        assert_eq!(foreign.feed_line(&question), None);
    }

    #[test]
    fn hs2_d0qtgb_async_questions_and_user_input_are_signalled_and_bounded() {
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T01:00:00Z"));
        reader.feed_line(&meta(SESSION));
        let asked = json!({"type":"AgentMessage","id":"item_q1","content":[{"type":"text","text":"synthetic"}],
            "phase":"final_answer","delivery":"async",
            "questions":[{"title":" Synthetic choice? ","options":["Alpha","", "Beta"]},{"title":"Free text?"}]});
        assert_eq!(
            reader.feed_line(&completed("2026-11-05T01:00:01Z", asked.clone())),
            Some(RolloutSignal::Question(AskedQuestion {
                id: "item_q1".into(),
                at: at("2026-11-05T01:00:01Z"),
                structured_reply: false,
                questions: vec![
                    AskedPrompt {
                        title: "Synthetic choice?".into(),
                        options: vec!["Alpha".into(), "Beta".into()]
                    },
                    AskedPrompt {
                        title: "Free text?".into(),
                        options: vec![]
                    },
                ],
            }))
        );
        assert_eq!(
            reader.feed_line(&completed(
                "2026-11-05T01:00:02Z",
                json!({"type":"UserMessage","id":"u1"})
            )),
            Some(RolloutSignal::UserInput)
        );
        // A final answer that is not asynchronous, an untitled or oversized question, and an
        // unsafe id are not questions.
        let mut plain = asked.clone();
        plain["delivery"] = json!("sync");
        assert_eq!(
            reader.feed_line(&completed("2026-11-05T01:00:03Z", plain)),
            None
        );
        let mut untitled = asked.clone();
        untitled["questions"] = json!([{"title":"  "}]);
        assert_eq!(
            reader.feed_line(&completed("2026-11-05T01:00:03Z", untitled)),
            None
        );
        let mut many = asked.clone();
        many["questions"] =
            json!([{"title":"1"},{"title":"2"},{"title":"3"},{"title":"4"},{"title":"5"}]);
        assert_eq!(
            reader.feed_line(&completed("2026-11-05T01:00:03Z", many)),
            None
        );
        let mut unsafe_id = asked.clone();
        unsafe_id["id"] = json!("bad id;");
        assert_eq!(
            reader.feed_line(&completed("2026-11-05T01:00:03Z", unsafe_id)),
            None
        );
        let mut long = asked.clone();
        long["questions"] = json!([{"title":"x".repeat(900),"options":["o".repeat(400)]}]);
        let Some(RolloutSignal::Question(bounded)) =
            reader.feed_line(&completed("2026-11-05T01:00:03Z", long))
        else {
            panic!("a long question is still a question");
        };
        assert_eq!(bounded.questions[0].title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(
            bounded.questions[0].options[0].chars().count(),
            MAX_OPTION_CHARS
        );
        // A question asked before the session reported is history, not a live prompt.
        assert_eq!(
            reader.feed_line(&completed("2026-11-05T00:59:59Z", asked)),
            None
        );
    }

    fn token_count(ts: &str, info: serde_json::Value) -> String {
        json!({"timestamp":ts,"type":"event_msg","payload":{"type":"token_count","info":info,"rate_limits":{"primary":{"used_percent":10.0}}}}).to_string()
    }

    #[test]
    fn hs2_1f2yab_token_counts_give_the_latest_context_and_window_only_when_reported() {
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T01:00:00Z"));
        // Before the rollout names this session nothing counts, even a live context reading.
        let first = token_count(
            "2026-11-05T01:00:05Z",
            json!({"last_token_usage":{"total_tokens":1200},"model_context_window":272000}),
        );
        assert_eq!(reader.feed_line(&first), None);
        assert_eq!(reader.feed_line(&meta(SESSION)), None);
        assert_eq!(
            reader.feed_line(&first),
            Some(RolloutSignal::Context(ContextReading {
                observed_at_ms: 1_793_840_405_000,
                used_tokens: 1200,
                context_window_tokens: Some(272_000),
            }))
        );
        // A numerator alone keeps the window unknown; the cumulative total is not read.
        assert_eq!(
            reader.feed_line(&token_count(
                "2026-11-05T01:00:06.250Z",
                json!({"last_token_usage":{"total_tokens":3400},"total_token_usage":{"total_tokens":9999}}),
            )),
            Some(RolloutSignal::Context(ContextReading {
                observed_at_ms: 1_793_840_406_250,
                used_tokens: 3400,
                context_window_tokens: None,
            }))
        );
        // Rate limits only, an empty count, a zero window and a record from before the report
        // carry no reading; a zero window is no window.
        for info in [
            serde_json::Value::Null,
            json!({}),
            json!({"last_token_usage":{"total_tokens":0},"model_context_window":272000}),
        ] {
            assert_eq!(
                reader.feed_line(&token_count("2026-11-05T01:00:07Z", info)),
                None
            );
        }
        assert_eq!(
            reader.feed_line(&token_count(
                "2026-11-05T01:00:07Z",
                json!({"last_token_usage":{"total_tokens":10},"model_context_window":0}),
            )),
            Some(RolloutSignal::Context(ContextReading {
                observed_at_ms: 1_793_840_407_000,
                used_tokens: 10,
                context_window_tokens: None,
            }))
        );
        assert_eq!(
            reader.feed_line(&token_count(
                "2026-11-05T00:59:59Z",
                json!({"last_token_usage":{"total_tokens":10}}),
            )),
            None
        );
        // A rollout for another session never verifies.
        let mut foreign = RolloutReader::new(SESSION, at("2026-11-05T01:00:00Z"));
        foreign.feed_line(&meta("00000000-0000-7000-8000-0000000000ff"));
        assert_eq!(foreign.feed_line(&first), None);
    }

    #[test]
    fn hs2_1f2yab_a_partly_written_token_count_waits_for_its_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T00:00:00Z"));
        let mut file = File::create(&path).unwrap();
        writeln!(file, "{}", meta(SESSION)).unwrap();
        let line = token_count(
            "2026-11-05T01:00:00Z",
            json!({"last_token_usage":{"total_tokens":42}}),
        );
        let (head, tail) = line.split_at(30);
        write!(file, "{head}").unwrap();
        file.flush().unwrap();
        assert!(reader.read_appended(&path).unwrap().is_empty());
        writeln!(file, "{tail}").unwrap();
        file.flush().unwrap();
        assert!(matches!(
            reader.read_appended(&path).unwrap().as_slice(),
            [RolloutSignal::Context(ContextReading {
                used_tokens: 42,
                ..
            })]
        ));
    }

    #[test]
    fn hs2_cyhawb_appended_reads_wait_for_a_whole_line_and_restart_on_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T00:00:00Z"));
        let mut file = File::create(&path).unwrap();
        writeln!(file, "{}", meta(SESSION)).unwrap();
        let line = started("2026-11-05T01:00:00Z", "t1");
        let (head, tail) = line.split_at(20);
        write!(file, "{head}").unwrap();
        file.flush().unwrap();
        assert!(reader.read_appended(&path).unwrap().is_empty());
        writeln!(file, "{tail}").unwrap();
        file.flush().unwrap();
        assert_eq!(
            reader.read_appended(&path).unwrap(),
            [RolloutSignal::Resumed]
        );
        assert!(reader.read_appended(&path).unwrap().is_empty());
        // A shorter replacement file is read from its start (and must verify again).
        std::fs::write(
            &path,
            format!("{}\n", started("2026-11-05T01:00:01Z", "t2")),
        )
        .unwrap();
        assert!(reader.read_appended(&path).unwrap().is_empty());
    }

    fn next(signals: &Receiver<Vec<RolloutSignal>>) -> Vec<RolloutSignal> {
        // HS2-AY33TG: the Home -> Sessions -> Rollout path can cross three
        // three-second settle windows plus delayed macOS stream startup under
        // full-suite load. The channel still waits for the event, not a fixed delay.
        signals
            .recv_timeout(Duration::from_secs(30))
            .expect("the rollout watch reports appended records")
    }

    #[test]
    fn hs2_cyhawb_the_watch_waits_for_the_rollout_then_follows_appends_until_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("codex-home");
        std::fs::create_dir_all(&home).unwrap();
        let (tx, signals) = channel();
        let watch = watch_rollout(&home, SESSION, at("2026-11-05T00:00:00Z"), move |batch| {
            let _ = tx.send(batch);
        })
        .unwrap();
        // Codex creates `sessions/` and the dated rollout only with the first turn.
        let day = home.join("sessions/2026/11/05");
        std::fs::create_dir_all(&day).unwrap();
        let rollout = day.join(format!("rollout-2026-11-05T00-00-00-{SESSION}.jsonl"));
        let mut file = File::create(&rollout).unwrap();
        writeln!(file, "{}", meta(SESSION)).unwrap();
        writeln!(file, "{}", started("2026-11-05T01:00:00Z", "t1")).unwrap();
        file.flush().unwrap();
        assert_eq!(next(&signals), [RolloutSignal::Resumed]);
        writeln!(
            file,
            "{}",
            complete(
                "2026-11-05T01:00:05Z",
                "t1",
                Some(json!({"codex_error_info":"other","message":"Synthetic failure."}))
            )
        )
        .unwrap();
        file.flush().unwrap();
        assert_eq!(
            next(&signals),
            [RolloutSignal::Halted {
                error_type: "other".into(),
                message: "Synthetic failure.".into()
            }]
        );
        drop(watch);
        writeln!(file, "{}", started("2026-11-05T01:01:00Z", "t2")).unwrap();
        file.flush().unwrap();
        // The dropped watch's thread ends and releases its callback without another report.
        assert_eq!(
            signals.recv_timeout(Duration::from_secs(30)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }

    /// HS2-TWE913: a rollout that already exists when the watch starts (a resumed session, or
    /// a watch resumed after a server restart) keeps reporting appends long after the one
    /// settle read, from filesystem notifications alone.
    #[test]
    fn hs2_twe913_an_existing_rollout_reports_appends_after_the_settle_read() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("codex-home");
        let day = home.join("sessions/2026/11/05");
        std::fs::create_dir_all(&day).unwrap();
        let rollout = day.join(format!("rollout-2026-11-05T00-00-00-{SESSION}.jsonl"));
        let mut file = File::create(&rollout).unwrap();
        writeln!(file, "{}", meta(SESSION)).unwrap();
        writeln!(file, "{}", started("2026-11-05T01:00:00Z", "t1")).unwrap();
        file.flush().unwrap();
        let (tx, signals) = channel();
        let watch = watch_rollout(&home, SESSION, at("2026-11-05T00:00:00Z"), move |batch| {
            let _ = tx.send(batch);
        })
        .unwrap();
        assert_eq!(next(&signals), [RolloutSignal::Resumed]);
        std::thread::sleep(STREAM_SETTLE + Duration::from_secs(1));
        for turn in ["t2", "t3"] {
            writeln!(file, "{}", started("2026-11-05T01:01:00Z", turn)).unwrap();
            file.flush().unwrap();
            assert_eq!(next(&signals), [RolloutSignal::Resumed], "turn {turn}");
        }
        // HS2-WAAKXQ: closing and reopening the writer must keep the same rollout live.
        drop(file);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&rollout)
            .unwrap();
        writeln!(file, "{}", started("2026-11-05T01:01:10Z", "t4")).unwrap();
        file.flush().unwrap();
        assert_eq!(next(&signals), [RolloutSignal::Resumed]);

        // A restarted watcher reads the old records for context but reports only new turns.
        drop(watch);
        let (tx, resumed_signals) = channel();
        let _resumed = watch_rollout(&home, SESSION, at("2026-11-05T01:01:30Z"), move |batch| {
            let _ = tx.send(batch);
        })
        .unwrap();
        assert_eq!(
            resumed_signals.recv_timeout(Duration::from_millis(200)),
            Err(RecvTimeoutError::Timeout)
        );
        writeln!(file, "{}", started("2026-11-05T01:02:00Z", "t5")).unwrap();
        file.flush().unwrap();
        assert_eq!(next(&resumed_signals), [RolloutSignal::Resumed]);
    }

    /// HS2-R3Y8Z7: a subagent's rollout, created while the watch follows the session, has
    /// its usage (only) delivered with the session's next batch, then each of its own appends
    /// is followed. Synthetic records only.
    #[test]
    fn hs2_r3y8z7_the_watch_follows_a_subagent_rollout_for_its_usage() {
        const CHILD: &str = "00000000-0000-7000-8000-0000000000c2";
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("codex-home");
        let day = home.join("sessions/2026/11/05");
        std::fs::create_dir_all(&day).unwrap();
        let rollout = day.join(format!("rollout-2026-11-05T00-00-00-{SESSION}.jsonl"));
        let mut file = File::create(&rollout).unwrap();
        writeln!(file, "{}", meta(SESSION)).unwrap();
        writeln!(file, "{}", started("2026-11-05T01:00:00Z", "t1")).unwrap();
        file.flush().unwrap();
        let (tx, signals) = channel();
        let _watch = watch_rollout(&home, SESSION, at("2026-11-05T00:00:00Z"), move |batch| {
            let _ = tx.send(batch);
        })
        .unwrap();
        assert_eq!(next(&signals), [RolloutSignal::Resumed]);
        let child_usage = |response: &str, input: u64| {
            json!({"timestamp":"2026-11-05T01:00:03Z","type":"token_usage_record","payload":{
                "response_id":response,"turn_id":"c1","root_turn_id":"c1","session_id":SESSION,
                "thread_id":CHILD,"usage":{"input_tokens":input,"output_tokens":1}}})
            .to_string()
        };
        let mut child =
            File::create(day.join(format!("rollout-2026-11-05T01-00-02-{CHILD}.jsonl"))).unwrap();
        writeln!(
            child,
            "{}",
            json!({"timestamp":"2026-11-05T01:00:02Z","type":"session_meta","payload":{
                "id":CHILD,"session_id":SESSION,"parent_thread_id":SESSION,
                "source":{"subagent":{"thread_spawn":{"parent_thread_id":SESSION,"depth":1}}}}})
        )
        .unwrap();
        // The copy of the parent's history is not the session's turn.
        writeln!(child, "{}", meta(SESSION)).unwrap();
        writeln!(child, "{}", started("2026-11-05T01:00:02Z", "t1")).unwrap();
        writeln!(child, "{}", child_usage("resp-child-1", 30)).unwrap();
        child.flush().unwrap();
        // The session's own next write wakes the watch even where `sessions/` reports late.
        writeln!(
            file,
            "{}",
            usage("2026-11-05T01:00:04Z", "t1", "resp-1", 10, 2)
        )
        .unwrap();
        file.flush().unwrap();
        let mut seen = Vec::new();
        while seen.len() < 2 {
            seen.extend(next(&signals));
        }
        let ids: Vec<_> = seen
            .iter()
            .map(|signal| match signal {
                RolloutSignal::Usage(usage) => usage.response_id.as_str(),
                other => panic!("only usage, got {other:?}"),
            })
            .collect();
        assert!(
            ids == ["resp-1", "resp-child-1"] || ids == ["resp-child-1", "resp-1"],
            "{ids:?}"
        );
        // The subagent's own append is followed without another write by the session.
        writeln!(child, "{}", child_usage("resp-child-2", 5)).unwrap();
        child.flush().unwrap();
        assert!(matches!(
            next(&signals).as_slice(),
            [RolloutSignal::Usage(usage)] if usage.response_id == "resp-child-2"
                && usage.tokens_in == 5
        ));
    }

    #[test]
    fn hs2_cyhawb_a_missing_home_is_reported_without_creating_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("absent");
        assert!(watch_rollout(&home, SESSION, OffsetDateTime::now_utc(), |_| {}).is_err());
        assert!(!home.exists());
    }

    /// HS2-WH40WD: completed commands, file changes, and MCP tool calls of codex-tui 0.167.2 are
    /// narrated as metadata only (the command line, changed paths, the tool's server and name);
    /// diffs, file contents, output, arguments, reasoning, and agent messages never are.
    #[test]
    fn hs2_wh40wd_completed_tool_items_narrate_metadata_only() {
        let mut reader = RolloutReader::new(SESSION, at("2026-11-05T00:00:00Z"));
        reader.feed_line(&meta(SESSION));
        let item = |item: serde_json::Value| {
            json!({"timestamp":"2026-11-05T01:00:00Z","type":"event_msg","payload":{"type":"item_completed","thread_id":SESSION,"turn_id":"t","item":item,"started_at_ms":1,"completed_at_ms":2}}).to_string()
        };
        assert_eq!(
            reader.feed_line(&item(json!({
                "type":"CommandExecution","id":"c1","command":["cargo","test","-p","synthetic"],
                "cwd":"/work","status":"completed","exit_code":0,"aggregated_output":"secret output"
            }))),
            Some(RolloutSignal::Activity(
                json!({"type":"commandExecution","command":"cargo test -p synthetic","exitCode":0})
            ))
        );
        // Codex wraps commands in a login shell; the script stays one quoted argument (HS2-RKYCTP).
        assert_eq!(
            reader.feed_line(&item(json!({
                "type":"CommandExecution","id":"c5",
                "command":["zsh","-lc","cd /work && rg -n overlay src"],"exitCode":1
            }))),
            Some(RolloutSignal::Activity(json!({
                "type":"commandExecution",
                "command":"zsh -lc 'cd /work && rg -n overlay src'",
                "exitCode":1
            })))
        );
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(
            reader.feed_line(&item(json!({
                "type":"FileChange","id":"f1","status":"completed",
                "changes":{"src/a.rs":{"type":"update","unified_diff":"secret diff"},"docs/b.md":{"type":"add","content":"secret body"}}
            }))),
            Some(RolloutSignal::Activity(json!({"type":"fileChange","changes":[{"path":"docs/b.md"},{"path":"src/a.rs"}]})))
        );
        assert_eq!(
            reader.feed_line(&item(json!({
                "type":"McpToolCall","id":"m1","server":"hotsheet","tool":"hotsheet_get",
                "arguments":{"id":"secret"},"status":"completed"
            }))),
            Some(RolloutSignal::Activity(
                json!({"type":"mcpToolCall","tool":"hotsheet_get","server":"hotsheet"})
            ))
        );
        // Reasoning and agent messages are not narrated, and empty items signal nothing.
        for skipped in [
            json!({"type":"Reasoning","id":"r1","summary_text":["private"],"raw_content":["private"]}),
            json!({"type":"AgentMessage","id":"a1","content":[{"type":"text","text":"private"}]}),
            json!({"type":"CommandExecution","id":"c2","command":[]}),
            json!({"type":"FileChange","id":"f2","changes":{}}),
        ] {
            assert_eq!(reader.feed_line(&item(skipped.clone())), None, "{skipped}");
        }
        // A long command is bounded.
        let long = "x".repeat(MAX_COMMAND_CHARS + 50);
        let Some(RolloutSignal::Activity(bounded)) = reader.feed_line(&item(
            json!({"type":"CommandExecution","id":"c3","command":long}),
        )) else {
            panic!("a long command still narrates");
        };
        assert_eq!(
            bounded["command"].as_str().unwrap().chars().count(),
            MAX_COMMAND_CHARS
        );
        // Items before the session reported are history, not narration.
        let mut late = RolloutReader::new(SESSION, at("2026-11-06T00:00:00Z"));
        late.feed_line(&meta(SESSION));
        assert_eq!(
            late.feed_line(&item(
                json!({"type":"CommandExecution","id":"c4","command":["ls"]})
            )),
            None
        );
    }
}
