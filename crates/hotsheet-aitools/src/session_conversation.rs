//! **Session conversations** (HS2-7NSYRN): the host's tool-neutral contract for reading a
//! hosted terminal's conversation from the tool's own session record, so "Continue with
//! <next>" on a terminal's limit halt can seed the new session with the transcript.
//!
//! A [`ConversationRead`] is a registry entry keyed by tool id that a first-party plugin
//! crate fills (`hotsheet-ai-drive`'s `install()`). It returns only the prose a person and
//! the agent exchanged: the person's prompts and the agent's text replies. Tool calls, tool
//! outputs, reasoning, injected context and subagent records are never returned. A tool that
//! nothing registered has no readable conversation.
//!
//! The host bounds what it hands on with [`bounded`]: the newest turns that fit, each turn
//! capped, and a count of the earliest turns left out so the seed can say so. The host reads
//! a conversation only when a person asks to continue it and keeps none of it.
//!
//! This module never names a tool (HS2-WXBD02).

use std::io;
use std::path::Path;
use std::sync::RwLock;

use hotsheet_sync::RwLockExt;

/// Who said one conversation turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationRole {
    /// The person driving the session.
    User,
    /// The session's agent.
    Assistant,
}

/// One turn of a session's conversation: consecutive text from one side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationTurn {
    pub role: ConversationRole,
    pub text: String,
}

/// Where one hosted session's own record is, as the host learned it from the tool's hooks.
#[derive(Debug, Clone, Copy)]
pub struct SessionRecord<'a> {
    /// The tool-native session id.
    pub session: &'a str,
    /// The transcript file the tool's hooks named, when it names one.
    pub transcript: Option<&'a Path>,
    /// The tool home its session files live under, when the tool keeps them there.
    pub home: Option<&'a Path>,
}

/// One tool's conversation reader, served by a plugin crate.
pub trait ConversationRead: Send + Sync {
    /// The tool id (plugin id) whose session records this reads.
    fn tool(&self) -> &'static str;

    /// The session's conversation, oldest turn first. `Ok(None)` when the record does not
    /// exist or this reader cannot address it.
    fn conversation(&self, record: &SessionRecord<'_>)
    -> io::Result<Option<Vec<ConversationTurn>>>;
}

static READERS: RwLock<Vec<&'static dyn ConversationRead>> = RwLock::new(Vec::new());

/// Make `reader` available in this process. Registering a tool again keeps the first.
pub fn register(reader: &'static dyn ConversationRead) {
    let mut readers = READERS.write_or_recover();
    if !readers.iter().any(|known| known.tool() == reader.tool()) {
        readers.push(reader);
    }
}

/// The conversation reader registered for `tool`, if any.
pub fn reader(tool: &str) -> Option<&'static dyn ConversationRead> {
    READERS
        .read_or_recover()
        .iter()
        .copied()
        .find(|reader| reader.tool() == tool)
}

/// The total characters of turn text a seed carries.
pub const SEED_MAX_CHARS: usize = 24_000;
/// The characters one turn keeps; a longer turn keeps its start and says it was cut.
pub const SEED_MAX_TURN_CHARS: usize = 4_000;

/// A conversation bounded for a seed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedConversation {
    /// The newest turns that fit, oldest first.
    pub turns: Vec<ConversationTurn>,
    /// How many of the earliest turns were left out to fit.
    pub omitted: usize,
    /// How many kept turns were cut to [`SEED_MAX_TURN_CHARS`].
    pub shortened: usize,
}

/// Keep the newest `turns` whose text fits in `max_chars` in total, each cut to
/// `max_turn_chars`. Empty turns are dropped first. The newest turn is always kept.
pub fn bounded(
    turns: Vec<ConversationTurn>,
    max_chars: usize,
    max_turn_chars: usize,
) -> BoundedConversation {
    let turns: Vec<ConversationTurn> = turns
        .into_iter()
        .filter_map(|turn| {
            let text = turn.text.trim();
            (!text.is_empty()).then(|| ConversationTurn {
                role: turn.role,
                text: text.to_owned(),
            })
        })
        .collect();
    let total = turns.len();
    let mut kept = Vec::new();
    let mut used = 0usize;
    let mut shortened = 0usize;
    for turn in turns.into_iter().rev() {
        let (text, cut) = cut_chars(&turn.text, max_turn_chars);
        let size = text.chars().count();
        if !kept.is_empty() && used + size > max_chars {
            break;
        }
        used += size;
        shortened += usize::from(cut);
        kept.push(ConversationTurn {
            role: turn.role,
            text,
        });
    }
    kept.reverse();
    BoundedConversation {
        omitted: total - kept.len(),
        turns: kept,
        shortened,
    }
}

/// `text` cut to `max` characters (on a character boundary), marked when cut.
fn cut_chars(text: &str, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        None => (text.to_owned(), false),
        Some((end, _)) => (format!("{} [shortened]", text[..end].trim_end()), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(role: ConversationRole, text: &str) -> ConversationTurn {
        ConversationTurn {
            role,
            text: text.to_owned(),
        }
    }

    #[test]
    fn hs2_7nsyrn_bounding_keeps_the_newest_turns_and_counts_the_rest() {
        let turns = vec![
            turn(ConversationRole::User, "aaaa"),
            turn(ConversationRole::Assistant, "bbbb"),
            turn(ConversationRole::User, "  "),
            turn(ConversationRole::User, "cccc"),
            turn(ConversationRole::Assistant, "dddd"),
        ];
        let all = bounded(turns.clone(), 100, 100);
        assert_eq!(all.turns.len(), 4, "the empty turn is dropped");
        assert_eq!((all.omitted, all.shortened), (0, 0));

        let newest = bounded(turns, 9, 100);
        assert_eq!(
            newest.turns,
            vec![
                turn(ConversationRole::User, "cccc"),
                turn(ConversationRole::Assistant, "dddd")
            ]
        );
        assert_eq!(newest.omitted, 2);
    }

    #[test]
    fn hs2_7nsyrn_a_long_turn_is_cut_on_a_character_boundary_and_the_newest_is_kept() {
        let long = "é".repeat(10);
        let cut = bounded(vec![turn(ConversationRole::Assistant, &long)], 3, 4);
        assert_eq!(cut.turns[0].text, "éééé [shortened]");
        assert_eq!((cut.omitted, cut.shortened), (0, 1));
        assert!(bounded(Vec::new(), 10, 10).turns.is_empty());
    }

    struct Synthetic;

    impl ConversationRead for Synthetic {
        fn tool(&self) -> &'static str {
            "synthetic-conversation"
        }
        fn conversation(
            &self,
            record: &SessionRecord<'_>,
        ) -> io::Result<Option<Vec<ConversationTurn>>> {
            Ok(Some(vec![turn(ConversationRole::User, record.session)]))
        }
    }

    #[test]
    fn hs2_7nsyrn_only_a_registered_tool_has_a_reader() {
        assert!(reader("synthetic-conversation").is_none());
        register(&Synthetic);
        register(&Synthetic);
        let read = reader("synthetic-conversation").expect("registered");
        let record = SessionRecord {
            session: "s1",
            transcript: None,
            home: None,
        };
        assert_eq!(
            read.conversation(&record).unwrap().unwrap()[0].text,
            "s1".to_owned()
        );
        assert!(reader("").is_none());
    }
}
