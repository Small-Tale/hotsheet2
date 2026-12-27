//! The Claude transcript and Codex rollout conversation readers, registered as the host's
//! tool-neutral [`hotsheet_aitools::session_conversation`] registry by [`crate::install`]
//! (HS2-7NSYRN). "Continue with <next>" on a terminal's limit halt seeds the new session
//! with what they return.
//!
//! Only prose is read: the person's prompts and the agent's text replies.
//!
//! - **Claude** (the transcript its hooks name): main-chain `user` rows whose content is text,
//!   and the text blocks of main-chain `assistant` rows. Tool calls, tool results, thinking,
//!   meta rows, sidechain and subagent rows, slash-command echoes and interrupt markers are
//!   skipped. A message streamed as several rows under one id counts each block once.
//! - **Codex** (the session's rollout under its `CODEX_HOME`): `event_msg` `user_message` and
//!   `agent_message`, or, from releases that write them instead, `item_completed`
//!   `UserMessage` and `AgentMessage` text content (asked questions, `delivery: "async"`,
//!   excepted). `response_item` records are never read: they also carry the injected
//!   instructions and environment context, and the command and tool records carry output.
//!
//! Both readers fail closed: an unrecognized row adds nothing, and a missing file reads as no
//! conversation. Nothing is logged or kept.

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use hotsheet_aitools::session_conversation::{
    ConversationRead, ConversationRole, ConversationTurn, SEED_MAX_TURN_CHARS, SessionRecord,
};
use serde_json::Value;

/// Register both readers with the host.
pub(crate) fn register() {
    hotsheet_aitools::session_conversation::register(&ClaudeConversation);
    hotsheet_aitools::session_conversation::register(&CodexConversation);
}

/// Turns as they are read: consecutive text from one side joins one turn, which keeps at most
/// one character more than a seed's per-turn cap so the host still marks it shortened.
#[derive(Default)]
struct Turns(Vec<ConversationTurn>);

impl Turns {
    fn push(&mut self, role: ConversationRole, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let limit = SEED_MAX_TURN_CHARS + 1;
        match self.0.last_mut() {
            Some(last) if last.role == role => {
                if last.text.chars().count() < limit {
                    last.text.push_str("\n\n");
                    last.text.push_str(text);
                    capped(&mut last.text, limit);
                }
            }
            _ => {
                let mut text = text.to_owned();
                capped(&mut text, limit);
                self.0.push(ConversationTurn { role, text });
            }
        }
    }
}

fn capped(text: &mut String, max: usize) {
    if let Some((end, _)) = text.char_indices().nth(max) {
        text.truncate(end);
    }
}

/// Each complete JSON line of `path`; `Ok(None)` when the file does not exist.
fn json_lines(path: &Path, mut each: impl FnMut(&Value)) -> io::Result<Option<()>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    for line in BufReader::new(file).lines() {
        let line = line?;
        if let Ok(value) = serde_json::from_str::<Value>(&line) {
            each(&value);
        }
    }
    Ok(Some(()))
}

/// Claude Code's session transcript.
struct ClaudeConversation;

/// User text Claude Code writes itself: slash-command echoes, their output, reminders and
/// interrupt markers. None of it is something the person said to the agent.
fn claude_noise(text: &str) -> bool {
    let text = text.trim_start();
    [
        "<command-",
        "<local-command-",
        "<system-reminder>",
        "Caveat:",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
        || text.starts_with("[Request interrupted by user")
}

fn claude_row(row: &Value, seen: &mut HashSet<u64>, turns: &mut Turns) {
    let main_chain = row.get("isSidechain").and_then(Value::as_bool) != Some(true)
        && row.get("isMeta").and_then(Value::as_bool) != Some(true)
        && row.get("parent_tool_use_id").is_none_or(Value::is_null);
    if !main_chain {
        return;
    }
    let Some(message) = row.get("message") else {
        return;
    };
    match row.get("type").and_then(Value::as_str) {
        Some("user") => match message.get("content") {
            Some(Value::String(text)) if !claude_noise(text) => {
                turns.push(ConversationRole::User, text);
            }
            Some(Value::Array(blocks)) => {
                // A row carrying a tool result is the tool's output, never the person's words.
                if blocks
                    .iter()
                    .any(|block| block.get("type").and_then(Value::as_str) == Some("tool_result"))
                {
                    return;
                }
                for text in text_blocks(blocks, "text") {
                    if !claude_noise(text) {
                        turns.push(ConversationRole::User, text);
                    }
                }
            }
            _ => {}
        },
        Some("assistant") => {
            let Some(Value::Array(blocks)) = message.get("content") else {
                return;
            };
            let id = message.get("id").and_then(Value::as_str).unwrap_or("");
            for text in text_blocks(blocks, "text") {
                // One streamed message repeats its blocks across rows under one id.
                let mut hasher = DefaultHasher::new();
                (id, text).hash(&mut hasher);
                if id.is_empty() || seen.insert(hasher.finish()) {
                    turns.push(ConversationRole::Assistant, text);
                }
            }
        }
        _ => {}
    }
}

/// The `text` of each block of type `kind`.
fn text_blocks<'a>(blocks: &'a [Value], kind: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    blocks.iter().filter_map(move |block| {
        (block.get("type").and_then(Value::as_str) == Some(kind))
            .then(|| block.get("text").and_then(Value::as_str))
            .flatten()
    })
}

impl ConversationRead for ClaudeConversation {
    fn tool(&self) -> &'static str {
        "claude"
    }

    fn conversation(
        &self,
        record: &SessionRecord<'_>,
    ) -> io::Result<Option<Vec<ConversationTurn>>> {
        let Some(transcript) = record.transcript else {
            return Ok(None);
        };
        let mut turns = Turns::default();
        let mut seen = HashSet::new();
        Ok(json_lines(transcript, |row| claude_row(row, &mut seen, &mut turns))?.map(|()| turns.0))
    }
}

/// Codex's session rollout.
struct CodexConversation;

/// The conversation in one rollout: event messages, and the item messages releases that
/// write them use instead. Only one of the two is returned, so no turn appears twice.
#[derive(Default)]
struct RolloutTurns {
    events: Turns,
    items: Turns,
}

fn codex_row(row: &Value, turns: &mut RolloutTurns) {
    if row.get("type").and_then(Value::as_str) != Some("event_msg") {
        return;
    }
    let Some(payload) = row.get("payload") else {
        return;
    };
    let message = || payload.get("message").and_then(Value::as_str);
    match payload.get("type").and_then(Value::as_str) {
        Some("user_message") => {
            if let Some(text) = message() {
                turns.events.push(ConversationRole::User, text);
            }
        }
        Some("agent_message") => {
            if let Some(text) = message() {
                turns.events.push(ConversationRole::Assistant, text);
            }
        }
        Some("item_completed") => {
            let Some(item) = payload.get("item") else {
                return;
            };
            let role = match item.get("type").and_then(Value::as_str) {
                Some("UserMessage") => ConversationRole::User,
                // An asked question waits on its own prompt (HS2-D0QTGB), not the transcript.
                Some("AgentMessage")
                    if item.get("delivery").and_then(Value::as_str) != Some("async") =>
                {
                    ConversationRole::Assistant
                }
                _ => return,
            };
            if let Some(Value::Array(blocks)) = item.get("content") {
                for text in text_blocks(blocks, "text") {
                    turns.items.push(role, text);
                }
            }
        }
        _ => {}
    }
}

impl ConversationRead for CodexConversation {
    fn tool(&self) -> &'static str {
        "codex"
    }

    fn conversation(
        &self,
        record: &SessionRecord<'_>,
    ) -> io::Result<Option<Vec<ConversationTurn>>> {
        let Some(home) = record.home else {
            return Ok(None);
        };
        let Some(rollout) =
            hotsheet_ticketing::metrics::codex_work::find_rollout(home, record.session)?
        else {
            return Ok(None);
        };
        let mut turns = RolloutTurns::default();
        Ok(
            json_lines(&rollout, |row| codex_row(row, &mut turns))?.map(|()| {
                if turns.items.0.is_empty() {
                    turns.events.0
                } else {
                    turns.items.0
                }
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    fn turn(role: ConversationRole, text: &str) -> ConversationTurn {
        ConversationTurn {
            role,
            text: text.to_owned(),
        }
    }

    #[test]
    fn hs2_7nsyrn_the_claude_transcript_reads_prompts_and_replies_only() {
        let transcript = fixtures().join("usage/claude/projects/k6-project/k6-session.jsonl");
        let record = SessionRecord {
            session: "k6-session",
            transcript: Some(&transcript),
            home: None,
        };
        let turns = ClaudeConversation.conversation(&record).unwrap().unwrap();
        // The tool result, sidechain and subagent rows, the bad line, the interrupt marker
        // and the repeated streamed rows add nothing.
        assert_eq!(
            turns,
            vec![
                turn(ConversationRole::User, "synthetic prompt one"),
                turn(ConversationRole::Assistant, "synthetic\n\nsynthetic"),
                turn(ConversationRole::User, "synthetic prompt two"),
                turn(
                    ConversationRole::Assistant,
                    "synthetic\n\nsynthetic\n\nsynthetic"
                ),
            ]
        );
    }

    #[test]
    fn hs2_7nsyrn_claude_skips_tool_calls_thinking_meta_and_command_echoes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let rows = [
            r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"synthetic meta"}}"#,
            r#"{"type":"user","message":{"role":"user","content":"<command-name>/clear</command-name>"}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"synthetic ask"},{"type":"image","source":{}}]}}"#,
            r#"{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"thinking","thinking":"synthetic secret thought"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"synthetic"}}]}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"synthetic output"}]}]}}"#,
            r#"{"type":"assistant","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"synthetic answer"}]}}"#,
            r#"{"type":"summary","summary":"synthetic"}"#,
        ];
        std::fs::write(&path, rows.join("\n")).unwrap();
        let record = SessionRecord {
            session: "s",
            transcript: Some(&path),
            home: None,
        };
        assert_eq!(
            ClaudeConversation.conversation(&record).unwrap().unwrap(),
            vec![
                turn(ConversationRole::User, "synthetic ask"),
                turn(ConversationRole::Assistant, "synthetic answer"),
            ]
        );
        let missing = dir.path().join("missing.jsonl");
        let record = SessionRecord {
            transcript: Some(&missing),
            ..record
        };
        assert_eq!(ClaudeConversation.conversation(&record).unwrap(), None);
        let record = SessionRecord {
            transcript: None,
            ..record
        };
        assert_eq!(ClaudeConversation.conversation(&record).unwrap(), None);
    }

    #[test]
    fn hs2_7nsyrn_the_codex_rollout_reads_event_messages_and_never_output() {
        let home = fixtures().join("conversation/codex");
        let record = SessionRecord {
            session: "00000000-0000-7000-8000-0000000007e1",
            transcript: None,
            home: Some(&home),
        };
        assert_eq!(
            CodexConversation.conversation(&record).unwrap().unwrap(),
            vec![
                turn(ConversationRole::User, "synthetic codex prompt one"),
                turn(
                    ConversationRole::Assistant,
                    "synthetic codex reply one\n\nsynthetic codex reply two"
                ),
                turn(ConversationRole::User, "synthetic codex prompt two"),
            ]
        );
    }

    #[test]
    fn hs2_7nsyrn_item_messages_replace_event_messages_and_skip_asked_questions() {
        let mut turns = RolloutTurns::default();
        for row in [
            r#"{"type":"event_msg","payload":{"type":"user_message","message":"synthetic event"}}"#,
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"synthetic item ask"}]}}}"#,
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","id":"q1","delivery":"async","content":[{"type":"text","text":"synthetic question"}],"questions":[]}}}"#,
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"c1","command":["synthetic"],"aggregated_output":"synthetic output"}}}"#,
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","id":"a1","content":[{"type":"text","text":"synthetic item reply"}]}}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"synthetic injected context"}]}}"#,
        ] {
            codex_row(&serde_json::from_str(row).unwrap(), &mut turns);
        }
        assert_eq!(turns.events.0.len(), 1);
        assert_eq!(
            turns.items.0,
            vec![
                turn(ConversationRole::User, "synthetic item ask"),
                turn(ConversationRole::Assistant, "synthetic item reply"),
            ]
        );
    }

    #[test]
    fn hs2_7nsyrn_a_missing_codex_record_has_no_conversation() {
        let home = fixtures().join("usage/codex");
        // The usage fixture's rollout exists but holds no conversation prose.
        let record = SessionRecord {
            session: "00000000-0000-7000-8000-00000000a6f1",
            transcript: None,
            home: Some(&home),
        };
        assert_eq!(
            CodexConversation.conversation(&record).unwrap(),
            Some(Vec::new())
        );
        let unknown = SessionRecord {
            session: "00000000-0000-7000-8000-0000000000ff",
            ..record
        };
        assert_eq!(CodexConversation.conversation(&unknown).unwrap(), None);
        let no_home = SessionRecord {
            home: None,
            ..record
        };
        assert_eq!(CodexConversation.conversation(&no_home).unwrap(), None);
    }

    #[test]
    fn hs2_7nsyrn_a_turn_keeps_one_character_past_the_seed_cap() {
        let mut turns = Turns::default();
        turns.push(ConversationRole::User, &"x".repeat(SEED_MAX_TURN_CHARS * 2));
        turns.push(ConversationRole::User, "more");
        assert_eq!(turns.0.len(), 1);
        assert_eq!(turns.0[0].text.chars().count(), SEED_MAX_TURN_CHARS + 1);
    }
}
