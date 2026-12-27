//! This crate's session follows as the host's tool-neutral
//! [`hotsheet_aitools::session_follow`] registries (HS2-9ZZ01R): the Claude transcript
//! follow and the Codex rollout follow, registered by [`crate::install`]. Each follow
//! decides once, when it starts, whether its reads go through the approved `ai-drive`
//! package ([`UsageReaders::admitted`], HS2-K6GW4E); the watchers stay in process.

use std::io;
use std::path::{Path, PathBuf};

use hotsheet_aitools::ai_drive_plugin::AiDriveRoute;
use hotsheet_aitools::session_follow::{
    FollowWatch, MessageCursor, MessageUsage, SessionSignal, SignalFollow, TranscriptFollow,
    TranscriptReaders,
};
use hotsheet_jobs::watch::StartStream;
use hotsheet_ticketing::pricing::Prices;
use time::OffsetDateTime;

use crate::UsageReaders;
use crate::claude_transcript_usage::{TranscriptFollower, watch_transcript, watch_transcript_with};
use crate::codex_rollout_watch::watch_rollout_with;

/// Register both follows with the host.
pub(crate) fn register() {
    hotsheet_aitools::session_follow::register_transcript(&ClaudeTranscripts);
    hotsheet_aitools::session_follow::register_signals(&CodexRollouts);
}

/// The Claude transcript follow (HS2-W2GNTT, HS2-JW6N67).
struct ClaudeTranscripts;

impl TranscriptFollow for ClaudeTranscripts {
    fn tool(&self) -> &'static str {
        "claude"
    }

    fn readers(&self, route: Option<&AiDriveRoute>) -> Box<dyn TranscriptReaders> {
        Box::new(ClaudeReaders(UsageReaders::admitted(route)))
    }

    fn watch(
        &self,
        transcript: &Path,
        on_change: Box<dyn FnMut() + Send>,
        start: Option<StartStream>,
    ) -> io::Result<FollowWatch> {
        match start {
            Some(start) => watch_transcript_with(transcript, on_change, start),
            None => watch_transcript(transcript, on_change),
        }
        .map(FollowWatch::new)
    }
}

/// One follow's readers: every cursor it creates reads through them.
struct ClaudeReaders(UsageReaders);

impl TranscriptReaders for ClaudeReaders {
    fn cursor(&self, offset: u64) -> Box<dyn MessageCursor> {
        Box::new(ClaudeCursor {
            follower: TranscriptFollower::new(offset),
            readers: self.0.clone(),
        })
    }

    fn subagent_cursor(&self, offset: u64) -> Box<dyn MessageCursor> {
        Box::new(ClaudeCursor {
            follower: TranscriptFollower::subagent(offset),
            readers: self.0.clone(),
        })
    }

    fn subagent_transcripts(&self, transcript: &Path) -> Vec<(String, PathBuf)> {
        self.0.claude_subagent_transcripts(transcript)
    }
}

struct ClaudeCursor {
    follower: TranscriptFollower,
    readers: UsageReaders,
}

impl MessageCursor for ClaudeCursor {
    fn resume_offset(&self) -> u64 {
        self.follower.resume_offset()
    }

    fn has_pending(&self) -> bool {
        self.follower.has_pending()
    }

    fn read_appended(&mut self, path: &Path, prices: Option<&Prices>) -> io::Result<()> {
        self.follower
            .read_appended_with(&self.readers, path, prices)
    }

    fn ready(&self, turn_ended: bool) -> Vec<MessageUsage> {
        self.follower.ready(turn_ended)
    }

    fn take_interrupt(&mut self) -> bool {
        self.follower.take_interrupt()
    }

    fn recorded(&mut self, count: usize) {
        self.follower.recorded(count);
    }
}

/// The Codex rollout follow (HS2-CYHAWB).
struct CodexRollouts;

impl SignalFollow for CodexRollouts {
    fn tool(&self) -> &'static str {
        "codex"
    }

    fn watch(
        &self,
        route: Option<&AiDriveRoute>,
        home: &Path,
        session: &str,
        live_after: OffsetDateTime,
        on_signals: Box<dyn FnMut(Vec<SessionSignal>) + Send>,
    ) -> io::Result<FollowWatch> {
        watch_rollout_with(
            home,
            session,
            live_after,
            UsageReaders::admitted(route),
            on_signals,
        )
        .map(FollowWatch::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// The registered Claude follow reads exactly what the follower it wraps reads.
    #[test]
    fn hs2_9zz01r_the_registered_transcript_follow_reads_like_its_follower() {
        crate::install();
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("session.jsonl");
        let row = |id: &str| {
            serde_json::json!({
                "type": "assistant",
                "timestamp": "2026-10-23T00:00:00Z",
                "message": {"id": id, "model": "synthetic-model",
                    "usage": {"input_tokens": 3, "output_tokens": 2}}
            })
            .to_string()
        };
        let mut file = std::fs::File::create(&transcript).unwrap();
        writeln!(file, "{}", row("m1")).unwrap();
        writeln!(file, "{}", row("m2")).unwrap();
        file.flush().unwrap();
        let follow = hotsheet_aitools::session_follow::transcript("claude");
        let readers = follow.readers(None);
        let mut cursor = readers.cursor(0);
        let mut native = TranscriptFollower::new(0);
        cursor.read_appended(&transcript, None).unwrap();
        native.read_appended(&transcript, None).unwrap();
        assert_eq!(cursor.ready(false), native.ready(false));
        assert_eq!(cursor.ready(true), native.ready(true));
        assert_eq!(cursor.ready(false).len(), 1, "the newest message waits");
        assert_eq!(cursor.resume_offset(), native.resume_offset());
        cursor.recorded(1);
        assert!(cursor.has_pending());
        assert!(!cursor.take_interrupt());
        assert!(readers.subagent_transcripts(&transcript).is_empty());
        assert_eq!(readers.subagent_cursor(5).resume_offset(), 5);
        // The watch wakes at once, before its stream is live.
        let (tx, woken) = channel();
        let _watch = follow
            .watch(
                &transcript,
                Box::new(move || {
                    let _ = tx.send(()); // the test may have finished; nothing to tell
                }),
                None,
            )
            .unwrap();
        woken.recv_timeout(Duration::from_secs(10)).unwrap();
        // A missing Codex home cannot be watched.
        let missing = hotsheet_aitools::session_follow::signals("codex").watch(
            None,
            &dir.path().join("no-home"),
            "00000000-0000-7000-8000-000000000001",
            OffsetDateTime::UNIX_EPOCH,
            Box::new(|_| {}),
        );
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
    }
}
