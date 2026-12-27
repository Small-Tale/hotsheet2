//! HS2-7NSYRN: seed a terminal opened by "Continue with <next>" on a limit halt
//! (HS2-NAR3Y0) with the halted terminal's transcript.
//!
//! The halted terminal's own session record is the one its tool's hooks reported: the
//! transcript a Claude follow reads, or the rollout a Codex watch reads. Its conversation is
//! read through the host's tool-neutral `hotsheet_aitools::session_conversation` registry,
//! bounded to the newest turns that fit, and framed as context only with the wording the chat
//! seed uses (HS2-PRBGRB). The text is held as the new terminal's pending prompt and delivered
//! through its session-push `message` adapter once the tool is ready, on the same readiness
//! events as an automation rule's ticket terminal prompt (HS2-NEHY0F).
//!
//! The conversation is read only when a person continues, and only the pending prompt keeps
//! it (in memory, until delivered or the terminal exits). Nothing is persisted or logged.
//! Where the halted tool provides no transcript, or the new tool cannot take messages, the new
//! shell opens unseeded and the reply says why.

use std::path::PathBuf;

use hotsheet_aitools::session_conversation::{
    self, ConversationRole, SEED_MAX_CHARS, SEED_MAX_TURN_CHARS, SessionRecord,
};
use serde::Serialize;

use crate::AppState;

/// Where a terminal's tool records its session, as its hooks reported it.
pub(crate) struct SourceRecord {
    pub(crate) tool: &'static str,
    pub(crate) session: String,
    pub(crate) transcript: Option<PathBuf>,
    pub(crate) home: Option<PathBuf>,
}

/// Whether the new session was seeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SeedStatus {
    /// The transcript is on its way to the new session as its first message.
    Seeded,
    /// The new shell opened without it; `reason` says why.
    Unseeded,
}

/// Why the new session opened unseeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UnseededReason {
    /// The halted terminal's tool reported no session record this server follows.
    NoSessionRecord,
    /// The halted tool's session record cannot be read as a conversation.
    TranscriptUnavailable,
    /// The record holds no prompt or reply yet.
    TranscriptEmpty,
    /// The new terminal's tool cannot take a pushed message.
    TargetCannotReceive,
}

/// The `seed` of a `POST /terminals` reply with `continue_from`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ContinueSeed {
    pub(crate) status: SeedStatus,
    /// The halted terminal's tool, when its session record was found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) source_tool: Option<String>,
    /// The turns the seed carries.
    pub(crate) turns: usize,
    /// The earliest turns left out so the seed fits.
    pub(crate) omitted_turns: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<UnseededReason>,
}

impl ContinueSeed {
    fn unseeded(source_tool: Option<&str>, reason: UnseededReason) -> Self {
        Self {
            status: SeedStatus::Unseeded,
            source_tool: source_tool.map(str::to_owned),
            turns: 0,
            omitted_turns: 0,
            reason: Some(reason),
        }
    }

    /// The same seed, refused because the new tool cannot take it.
    pub(crate) fn undeliverable(self) -> Self {
        Self::unseeded(
            self.source_tool.as_deref(),
            UnseededReason::TargetCannotReceive,
        )
    }
}

/// The session record terminal `terminal`'s tool reported, from whichever follow reads it.
fn source_record(state: &AppState, terminal: &str) -> Option<SourceRecord> {
    super::claude_usage::session_record(state, terminal)
        .or_else(|| super::codex_watch::session_record(state, terminal))
}

/// The plugin's display name for `tool`, or the id.
fn tool_label(state: &AppState, tool: &str) -> String {
    hotsheet_plugins::find_in(tool, &state.plugin_dirs)
        .map(|plugin| plugin.manifest.display_name.clone())
        .unwrap_or_else(|| tool.to_owned())
}

/// Whether `tool`'s plugin declares a session-push mechanism.
pub(crate) fn can_receive(state: &AppState, tool: &str) -> bool {
    hotsheet_plugins::find_in(tool, &state.plugin_dirs)
        .is_some_and(|plugin| plugin.manifest.session_push.is_some())
}

/// The seed text for the new session, when the halted terminal `source` has a readable
/// conversation, and the reply's account of it. Blocking: it reads the session record.
pub(crate) fn prepare(state: &AppState, source: &str) -> (Option<String>, ContinueSeed) {
    let Some(record) = source_record(state, source) else {
        return (
            None,
            ContinueSeed::unseeded(None, UnseededReason::NoSessionRecord),
        );
    };
    let unavailable = || {
        (
            None,
            ContinueSeed::unseeded(Some(record.tool), UnseededReason::TranscriptUnavailable),
        )
    };
    let Some(reader) = session_conversation::reader(record.tool) else {
        return unavailable();
    };
    let read = reader.conversation(&SessionRecord {
        session: &record.session,
        transcript: record.transcript.as_deref(),
        home: record.home.as_deref(),
    });
    let turns = match read {
        Ok(Some(turns)) => turns,
        Ok(None) => return unavailable(),
        Err(error) => {
            // The error names the file at most; no record content is logged.
            tracing::warn!(terminal = source, %error, "could not read a halted session's transcript");
            return unavailable();
        }
    };
    let bounded = session_conversation::bounded(turns, SEED_MAX_CHARS, SEED_MAX_TURN_CHARS);
    if bounded.turns.is_empty() {
        return (
            None,
            ContinueSeed::unseeded(Some(record.tool), UnseededReason::TranscriptEmpty),
        );
    }
    let text = seed_text(&tool_label(state, record.tool), &bounded);
    (
        Some(text),
        ContinueSeed {
            status: SeedStatus::Seeded,
            source_tool: Some(record.tool.to_owned()),
            turns: bounded.turns.len(),
            omitted_turns: bounded.omitted,
            reason: None,
        },
    )
}

/// The context-only framing of the chat seed (HS2-PRBGRB), then the turns.
fn seed_text(source: &str, conversation: &session_conversation::BoundedConversation) -> String {
    let mut text = format!(
        "Here is a transcript of my earlier session with {source}, provided for context only. \
         Please read it so you have the full history, but do not take any actions based on it \
         yet — wait for my next message."
    );
    match conversation.omitted {
        0 => {}
        1 => text.push_str("\n\nThe earliest turn was left out to fit."),
        omitted => text.push_str(&format!(
            "\n\nThe earliest {omitted} turns were left out to fit."
        )),
    }
    for turn in &conversation.turns {
        let speaker = match turn.role {
            ConversationRole::User => "Me",
            ConversationRole::Assistant => source,
        };
        text.push_str(&format!("\n\n**{speaker}:**\n{}", turn.text));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_aitools::session_conversation::{BoundedConversation, ConversationTurn};

    #[test]
    fn hs2_7nsyrn_the_seed_is_framed_as_context_and_names_left_out_turns() {
        let conversation = BoundedConversation {
            turns: vec![
                ConversationTurn {
                    role: ConversationRole::User,
                    text: "synthetic ask".into(),
                },
                ConversationTurn {
                    role: ConversationRole::Assistant,
                    text: "synthetic reply".into(),
                },
            ],
            omitted: 3,
            shortened: 0,
        };
        let text = seed_text("Synthetic Tool", &conversation);
        assert!(text.starts_with(
            "Here is a transcript of my earlier session with Synthetic Tool, provided for \
             context only."
        ));
        assert!(text.contains("do not take any actions based on it yet"));
        assert!(text.contains("\n\nThe earliest 3 turns were left out to fit."));
        assert!(
            text.ends_with("\n\n**Me:**\nsynthetic ask\n\n**Synthetic Tool:**\nsynthetic reply")
        );
        let one = seed_text(
            "Synthetic Tool",
            &BoundedConversation {
                omitted: 1,
                ..conversation.clone()
            },
        );
        assert!(one.contains("The earliest turn was left out to fit."));
        let none = seed_text(
            "Synthetic Tool",
            &BoundedConversation {
                omitted: 0,
                ..conversation
            },
        );
        assert!(!none.contains("left out"));
    }

    #[test]
    fn hs2_7nsyrn_the_reply_serializes_status_and_reason_in_snake_case() {
        let seed = ContinueSeed::unseeded(Some("synthetic"), UnseededReason::NoSessionRecord)
            .undeliverable();
        assert_eq!(
            serde_json::to_value(&seed).unwrap(),
            serde_json::json!({
                "status": "unseeded",
                "source_tool": "synthetic",
                "turns": 0,
                "omitted_turns": 0,
                "reason": "target_cannot_receive",
            })
        );
    }
}
