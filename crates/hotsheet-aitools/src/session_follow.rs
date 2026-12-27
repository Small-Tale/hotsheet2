//! **Session follows** (HS2-9ZZ01R): the host's tool-neutral contract for following a
//! hosted terminal's own session files while the tool runs.
//!
//! Two follow shapes exist, each a registry keyed by tool id that a first-party plugin
//! crate fills (`hotsheet-ai-drive`'s `install()`, which keeps HS2-FDNC72's native
//! in-process fallback and HS2-K6GW4E's plugin-read routing):
//!
//! - a [`TranscriptFollow`] reads a session transcript's per-message usage rows (and the
//!   transcripts of its background subagents) through [`MessageCursor`]s the host keeps,
//!   woken by a transcript watch;
//! - a [`SignalFollow`] watches a session's own record file and delivers each batch of
//!   [`SessionSignal`]s (response usage, context readings, asked questions, turn
//!   boundaries and narrated activity) in file order.
//!
//! The host keeps every cursor, the attribution, pricing and metrics storage. Each follow
//! returns a [`FollowWatch`]: dropping it stops the watcher. A tool that nothing registered
//! follows nothing: its readers read no rows and its watches fail as unsupported.
//!
//! This module never names a tool (HS2-WXBD02).

use std::any::Any;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use hotsheet_jobs::watch::StartStream;
use hotsheet_sync::RwLockExt;
use hotsheet_ticketing::metrics::ClaudeTokenCategories;
use hotsheet_ticketing::pricing::Prices;
use serde::Deserialize;
use time::OffsetDateTime;

use crate::ai_drive_plugin::AiDriveRoute;
use crate::drive::Usage;

/// One final assistant message's numeric usage from a session transcript (HS2-SSMDQ1).
#[derive(Debug, Clone, PartialEq)]
pub struct MessageUsage {
    /// The tool's message id: the identity that keeps a message counted once.
    pub message_id: String,
    /// The transcript row's timestamp, as written (may be empty).
    pub timestamp: String,
    pub usage: Usage,
    pub categories: Option<ClaudeTokenCategories>,
}

/// What an appended session record means for the terminal running the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionSignal {
    /// A turn ended on an error the tool will not retry; the session waits for the user.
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
    /// A completed command, file change, or MCP tool call, or a turn that ended normally, as
    /// an item `hotsheet_ticketing::activity` maps (HS2-WH40WD). Only metadata is projected:
    /// the command line, changed paths, the tool's server and name.
    Activity(serde_json::Value),
}

/// A question the agent asked, bounded like the in-app question prompt (HS2-D0QTGB).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedQuestion {
    /// The record's item id, unique per question within the session.
    pub id: String,
    /// The verified record's own time, stable when the session is replayed.
    pub at: OffsetDateTime,
    /// One to four questions, each with its offered option labels.
    pub questions: Vec<AskedPrompt>,
    /// The verified session identifies a release that parses native text replies.
    pub structured_reply: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AskedPrompt {
    pub title: String,
    #[serde(default)]
    pub options: Vec<String>,
}

/// The latest active context of a session (HS2-1F2YAB).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextReading {
    /// The record's own timestamp, in milliseconds since the Unix epoch.
    pub observed_at_ms: u64,
    /// The last response's total tokens: the context the next turn starts from.
    pub used_tokens: u64,
    /// The model's context window, only when the tool reports it.
    pub context_window_tokens: Option<u64>,
}

/// The numeric usage of one model response, keyed for deduplication by `response_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseUsage {
    pub response_id: String,
    pub model: Option<String>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// The cached subset of `tokens_in` (HS2-ZBP3G1).
    pub cache_read_in: u64,
}

/// A live follow's watcher. Dropping it stops the watcher.
pub struct FollowWatch {
    _watcher: Box<dyn Any + Send>,
}

impl FollowWatch {
    /// Wrap the tool's own watcher, which stops when dropped.
    pub fn new(watcher: impl Any + Send) -> Self {
        Self {
            _watcher: Box::new(watcher),
        }
    }
}

impl std::fmt::Debug for FollowWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FollowWatch")
    }
}

/// One transcript's read position and its messages read but not yet recorded.
pub trait MessageCursor: Send {
    /// The point a later cursor must resume from so no unrecorded message is skipped.
    fn resume_offset(&self) -> u64;

    /// Whether any message has been read but not yet handed out as recorded.
    fn has_pending(&self) -> bool;

    /// Read the complete rows appended since the last call, pricing each message by
    /// `prices`. A missing file reads nothing.
    fn read_appended(&mut self, path: &Path, prices: Option<&Prices>) -> io::Result<()>;

    /// The final messages, oldest first; all of them when `turn_ended`. They stay pending
    /// until [`Self::recorded`] confirms them.
    fn ready(&self, turn_ended: bool) -> Vec<MessageUsage>;

    /// Whether the transcript showed a person interrupting the turn since the last call;
    /// taking it clears it.
    fn take_interrupt(&mut self) -> bool;

    /// The first `count` messages from [`Self::ready`] were recorded.
    fn recorded(&mut self, count: usize);
}

/// Where one follow's transcript rows are read, chosen when the follow starts.
pub trait TranscriptReaders: Send {
    /// A cursor over a session's main transcript after byte `offset`.
    fn cursor(&self, offset: u64) -> Box<dyn MessageCursor>;

    /// A cursor over one background subagent's own transcript after byte `offset`.
    fn subagent_cursor(&self, offset: u64) -> Box<dyn MessageCursor>;

    /// The session's background subagent transcripts as `(agent id, path)`, sorted by id.
    fn subagent_transcripts(&self, transcript: &Path) -> Vec<(String, PathBuf)>;
}

/// One tool's transcript follow, served by a plugin crate.
pub trait TranscriptFollow: Send + Sync {
    /// The tool id (plugin id) whose transcripts this follows.
    fn tool(&self) -> &'static str;

    /// The readers a follow starting now uses: through `route`'s approved package when it
    /// admits one, in process otherwise.
    fn readers(&self, route: Option<&AiDriveRoute>) -> Box<dyn TranscriptReaders>;

    /// Call `on_change` from a background thread whenever `transcript` (or its session's
    /// own files) may have changed. `start`, when given, starts the notification stream in
    /// place of the platform's (a test's in-process stream, HS2-1Z17A4).
    fn watch(
        &self,
        transcript: &Path,
        on_change: Box<dyn FnMut() + Send>,
        start: Option<StartStream>,
    ) -> io::Result<FollowWatch>;
}

/// One tool's session-signal follow, served by a plugin crate.
pub trait SignalFollow: Send + Sync {
    /// The tool id (plugin id) whose session records this follows.
    fn tool(&self) -> &'static str;

    /// Follow `session`'s record file under the tool's `home` and call `on_signals` from a
    /// background thread with each batch of signals, in file order; only records from
    /// `live_after` on count. The records are read through `route`'s approved package when
    /// it admits one, in process otherwise.
    fn watch(
        &self,
        route: Option<&AiDriveRoute>,
        home: &Path,
        session: &str,
        live_after: OffsetDateTime,
        on_signals: Box<dyn FnMut(Vec<SessionSignal>) + Send>,
    ) -> io::Result<FollowWatch>;
}

static TRANSCRIPTS: RwLock<Vec<&'static dyn TranscriptFollow>> = RwLock::new(Vec::new());
static SIGNALS: RwLock<Vec<&'static dyn SignalFollow>> = RwLock::new(Vec::new());

/// Make `follow` available in this process. Registering a tool again keeps the first.
pub fn register_transcript(follow: &'static dyn TranscriptFollow) {
    let mut follows = TRANSCRIPTS.write_or_recover();
    if !follows.iter().any(|known| known.tool() == follow.tool()) {
        follows.push(follow);
    }
}

/// Make `follow` available in this process. Registering a tool again keeps the first.
pub fn register_signals(follow: &'static dyn SignalFollow) {
    let mut follows = SIGNALS.write_or_recover();
    if !follows.iter().any(|known| known.tool() == follow.tool()) {
        follows.push(follow);
    }
}

/// The transcript follow registered for `tool`, or one that follows nothing.
pub fn transcript(tool: &str) -> &'static dyn TranscriptFollow {
    TRANSCRIPTS
        .read_or_recover()
        .iter()
        .copied()
        .find(|follow| follow.tool() == tool)
        .unwrap_or(&Unregistered)
}

/// The signal follow registered for `tool`, or one that follows nothing.
pub fn signals(tool: &str) -> &'static dyn SignalFollow {
    SIGNALS
        .read_or_recover()
        .iter()
        .copied()
        .find(|follow| follow.tool() == tool)
        .unwrap_or(&Unregistered)
}

/// The follow of a tool nothing registered: no rows, and every watch unsupported.
struct Unregistered;

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "session follows are not available in this build",
    )
}

impl TranscriptFollow for Unregistered {
    fn tool(&self) -> &'static str {
        ""
    }

    fn readers(&self, _route: Option<&AiDriveRoute>) -> Box<dyn TranscriptReaders> {
        Box::new(Unregistered)
    }

    fn watch(
        &self,
        _transcript: &Path,
        _on_change: Box<dyn FnMut() + Send>,
        _start: Option<StartStream>,
    ) -> io::Result<FollowWatch> {
        Err(unsupported())
    }
}

impl SignalFollow for Unregistered {
    fn tool(&self) -> &'static str {
        ""
    }

    fn watch(
        &self,
        _route: Option<&AiDriveRoute>,
        _home: &Path,
        _session: &str,
        _live_after: OffsetDateTime,
        _on_signals: Box<dyn FnMut(Vec<SessionSignal>) + Send>,
    ) -> io::Result<FollowWatch> {
        Err(unsupported())
    }
}

impl TranscriptReaders for Unregistered {
    fn cursor(&self, offset: u64) -> Box<dyn MessageCursor> {
        Box::new(Unread(offset))
    }

    fn subagent_cursor(&self, offset: u64) -> Box<dyn MessageCursor> {
        Box::new(Unread(offset))
    }

    fn subagent_transcripts(&self, _transcript: &Path) -> Vec<(String, PathBuf)> {
        Vec::new()
    }
}

/// A cursor that reads nothing and stays where it started.
struct Unread(u64);

impl MessageCursor for Unread {
    fn resume_offset(&self) -> u64 {
        self.0
    }

    fn has_pending(&self) -> bool {
        false
    }

    fn read_appended(&mut self, _path: &Path, _prices: Option<&Prices>) -> io::Result<()> {
        Ok(())
    }

    fn ready(&self, _turn_ended: bool) -> Vec<MessageUsage> {
        Vec::new()
    }

    fn take_interrupt(&mut self) -> bool {
        false
    }

    fn recorded(&mut self, _count: usize) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A synthetic tool: every read appends one message named for the cursor's offset, and
    /// a watch calls back once, synchronously.
    struct Synthetic(&'static str);

    struct Counting {
        offset: u64,
        pending: Vec<MessageUsage>,
    }

    impl MessageCursor for Counting {
        fn resume_offset(&self) -> u64 {
            self.offset
        }
        fn has_pending(&self) -> bool {
            !self.pending.is_empty()
        }
        fn read_appended(&mut self, _path: &Path, _prices: Option<&Prices>) -> io::Result<()> {
            self.pending.push(MessageUsage {
                message_id: format!("m{}", self.offset),
                timestamp: String::new(),
                usage: Usage::default(),
                categories: None,
            });
            self.offset += 1;
            Ok(())
        }
        fn ready(&self, _turn_ended: bool) -> Vec<MessageUsage> {
            self.pending.clone()
        }
        fn take_interrupt(&mut self) -> bool {
            false
        }
        fn recorded(&mut self, count: usize) {
            self.pending.drain(..count);
        }
    }

    impl TranscriptReaders for Synthetic {
        fn cursor(&self, offset: u64) -> Box<dyn MessageCursor> {
            Box::new(Counting {
                offset,
                pending: Vec::new(),
            })
        }
        fn subagent_cursor(&self, offset: u64) -> Box<dyn MessageCursor> {
            self.cursor(offset + 100)
        }
        fn subagent_transcripts(&self, transcript: &Path) -> Vec<(String, PathBuf)> {
            vec![(self.0.to_owned(), transcript.to_path_buf())]
        }
    }

    impl TranscriptFollow for Synthetic {
        fn tool(&self) -> &'static str {
            self.0
        }
        fn readers(&self, route: Option<&AiDriveRoute>) -> Box<dyn TranscriptReaders> {
            assert!(route.is_none());
            Box::new(Synthetic(self.0))
        }
        fn watch(
            &self,
            _transcript: &Path,
            mut on_change: Box<dyn FnMut() + Send>,
            _start: Option<StartStream>,
        ) -> io::Result<FollowWatch> {
            on_change();
            Ok(FollowWatch::new(()))
        }
    }

    impl SignalFollow for Synthetic {
        fn tool(&self) -> &'static str {
            self.0
        }
        fn watch(
            &self,
            _route: Option<&AiDriveRoute>,
            _home: &Path,
            session: &str,
            _live_after: OffsetDateTime,
            mut on_signals: Box<dyn FnMut(Vec<SessionSignal>) + Send>,
        ) -> io::Result<FollowWatch> {
            on_signals(vec![SessionSignal::Usage(ResponseUsage {
                response_id: format!("{}:{session}", self.0),
                model: None,
                tokens_in: 1,
                tokens_out: 2,
                cache_read_in: 0,
            })]);
            Ok(FollowWatch::new(()))
        }
    }

    #[test]
    fn hs2_9zz01r_follows_route_to_the_tool_registered_for_them() {
        let path = Path::new("synthetic/transcript.jsonl");
        // Nothing registered: readers read nothing and every watch is unsupported.
        let readers = transcript("first").readers(None);
        let mut cursor = readers.cursor(7);
        cursor.read_appended(path, None).unwrap();
        assert_eq!(cursor.resume_offset(), 7);
        assert!(!cursor.has_pending() && cursor.ready(true).is_empty());
        assert!(!cursor.take_interrupt());
        assert_eq!(readers.subagent_cursor(3).resume_offset(), 3);
        assert!(readers.subagent_transcripts(path).is_empty());
        let unsupported = transcript("first")
            .watch(path, Box::new(|| {}), None)
            .unwrap_err();
        assert_eq!(unsupported.kind(), io::ErrorKind::Unsupported);
        let watch = signals("first").watch(
            None,
            path,
            "s",
            OffsetDateTime::UNIX_EPOCH,
            Box::new(|_| {}),
        );
        assert_eq!(watch.unwrap_err().kind(), io::ErrorKind::Unsupported);

        register_transcript(&Synthetic("first"));
        register_transcript(&Synthetic("second"));
        register_signals(&Synthetic("first"));
        let readers = transcript("first").readers(None);
        let mut cursor = readers.cursor(7);
        cursor.read_appended(path, None).unwrap();
        assert_eq!(cursor.resume_offset(), 8);
        assert_eq!(cursor.ready(false)[0].message_id, "m7");
        cursor.recorded(1);
        assert!(!cursor.has_pending());
        assert_eq!(readers.subagent_cursor(1).resume_offset(), 101);
        assert_eq!(
            transcript("second")
                .readers(None)
                .subagent_transcripts(path)[0]
                .0,
            "second"
        );
        let woken = Arc::new(AtomicUsize::new(0));
        let counter = woken.clone();
        let _watch = transcript("first")
            .watch(
                path,
                Box::new(move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                }),
                None,
            )
            .unwrap();
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        let (tx, rx) = std::sync::mpsc::channel();
        let _watch = signals("first")
            .watch(
                None,
                path,
                "s",
                OffsetDateTime::UNIX_EPOCH,
                Box::new(move |batch| tx.send(batch).unwrap()),
            )
            .unwrap();
        assert!(matches!(
            rx.recv().unwrap().as_slice(),
            [SessionSignal::Usage(usage)] if usage.response_id == "first:s"
        ));
        // A signal follow for another tool is still unregistered.
        assert!(
            signals("second")
                .watch(
                    None,
                    path,
                    "s",
                    OffsetDateTime::UNIX_EPOCH,
                    Box::new(|_| {})
                )
                .is_err()
        );
    }
}
