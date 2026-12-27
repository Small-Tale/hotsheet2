//! The Codex TUI's one-shot startup adapter (HS2-4R5MNJ), which HS2-THVXSE moved here from
//! the server. The `codex-queue` mechanism offers it as its `StartupPush` adapter.
//!
//! Only a newly spawned, Hot Sheet-owned Codex TUI gets this one-shot address. The first
//! prompt starts Codex's SessionStart hook, which replaces this adapter with the
//! thread-specific queue adapter. No daemon-wide cwd lookup is involved.
//!
//! A paste typed while Codex still shows a first-run dialog (update notice, folder trust,
//! hooks review) can be lost, and Codex fires no hook before its first prompt. So the
//! prompt is pasted only once the TUI's output shows its composer ([`composer_shown`]).
//! Until then the adapter keeps it (`Held`) and pastes it itself, exactly once, when the
//! composer appears; past the host's hold it gives up and pastes nothing into whatever is
//! on screen.

use std::sync::Mutex;

use hotsheet_aitools::session_push::{
    PushError, PushMessage, PushReceipt, SessionPush, StartupPush, StartupTerminal,
};
use hotsheet_sync::LockExt;

/// The startup adapter's mechanism name, which its receipts report.
pub const MECHANISM: &str = "codex-pty-bootstrap";

/// The recent output kept to decide what the TUI shows now.
const COMPOSER_TAIL_CHARS: usize = 16 * 1024;

/// Text the Codex TUI shows only in its composer, when it is ready for a prompt.
const COMPOSER_MARKERS: &[&str] = &["Ask Codex to do anything"];
/// Text of screens that take input instead of the composer: the update notice, folder
/// trust, the hooks review, and a composer that is still starting.
const NOT_READY_MARKERS: &[&str] = &[
    "Update available!",
    "Trust this folder?",
    "Hooks need review",
    "Waiting for startup",
];

/// HS2-4R5MNJ: whether the Codex TUI's latest output shows its composer: the composer's
/// placeholder was drawn after the last first-run dialog or start-up notice. Pure, over
/// output with terminal controls already removed.
fn composer_shown(text: &str) -> bool {
    let last = |markers: &[&str]| markers.iter().filter_map(|marker| text.rfind(marker)).max();
    match (last(COMPOSER_MARKERS), last(NOT_READY_MARKERS)) {
        (Some(composer), Some(dialog)) => composer > dialog,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// Printable text of terminal output: escape sequences (CSI, OSC, single-character
/// escapes) and other controls removed, newlines kept.
fn printable(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\x1b' => match chars.next() {
                Some('[') => {
                    // CSI: parameters and intermediates up to a final byte.
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']' | 'P' | '_' | '^') => {
                    // OSC/DCS/APC/PM: up to BEL or ST.
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' => out.push('\n'),
            character if character.is_control() => {}
            character => out.push(character),
        }
    }
    out
}

#[derive(Default)]
struct Bootstrap {
    /// The TUI's recent output, terminal controls removed.
    tail: String,
    /// The prompt waiting for the composer, and when it stops waiting.
    held: Option<(String, u64)>,
    /// The prompt pasted, once.
    pasted: Option<String>,
}

/// The startup adapter of a freshly launched Codex TUI.
pub struct CodexStartupPush {
    inner: Mutex<Bootstrap>,
    terminal: StartupTerminal,
}

impl CodexStartupPush {
    pub fn new(terminal: StartupTerminal) -> Self {
        Self {
            inner: Mutex::new(Bootstrap::default()),
            terminal,
        }
    }

    fn paste(&self, text: &str) -> Result<(), PushError> {
        // Bracketed paste keeps embedded newlines inside one prompt; CR submits it.
        (self.terminal.write)(format!("\x1b[200~{text}\x1b[201~\r").into_bytes())
    }

    fn now_ms(&self) -> u64 {
        (self.terminal.now_ms)()
    }
}

impl StartupPush for CodexStartupPush {
    fn observe(&self, output: &[u8]) -> bool {
        let mut inner = self.inner.lock_or_recover();
        inner.tail.push_str(&printable(output));
        if inner.tail.len() > COMPOSER_TAIL_CHARS {
            let mut cut = inner.tail.len() - COMPOSER_TAIL_CHARS;
            while !inner.tail.is_char_boundary(cut) {
                cut += 1;
            }
            inner.tail.drain(..cut);
        }
        let Some((text, until)) = inner.held.clone() else {
            return false;
        };
        if self.now_ms() > until {
            // Never ready within the bound: nothing is pasted into what the TUI shows.
            inner.held = None;
            return false;
        }
        if !composer_shown(&inner.tail) || self.paste(&text).is_err() {
            return false;
        }
        inner.held = None;
        inner.pasted = Some(text);
        true
    }
}

impl SessionPush for CodexStartupPush {
    fn mechanism(&self) -> &'static str {
        MECHANISM
    }
    fn session_id(&self) -> Option<String> {
        None
    }
    fn delivered_prompt(&self) -> Option<String> {
        self.inner.lock_or_recover().pasted.clone()
    }
    fn message(&self, message: &PushMessage) -> Result<PushReceipt, PushError> {
        let PushMessage::Prompt { text, .. } = message else {
            return Err(PushError::Unsupported(
                "Codex cannot run UI commands".into(),
            ));
        };
        if text.trim().is_empty()
            || text
                .chars()
                .any(|character| character.is_control() && character != '\n' && character != '\t')
        {
            return Err(PushError::Invalid(
                "Codex bootstrap prompt is empty or contains terminal control characters".into(),
            ));
        }
        let receipt = PushReceipt {
            mechanism: MECHANISM,
            session_id: None,
            confirmed: false,
        };
        let mut inner = self.inner.lock_or_recover();
        if let Some(pasted) = &inner.pasted {
            // The held prompt was pasted when the composer appeared: that is its delivery.
            return if pasted == text {
                Ok(receipt)
            } else {
                Err(PushError::Unreachable(
                    "waiting for Codex SessionStart after the first prompt".into(),
                ))
            };
        }
        let now = self.now_ms();
        if let Some((held, until)) = &inner.held {
            if now > *until {
                inner.held = None;
                return Err(PushError::Unreachable(
                    "Codex did not show its composer in time; nothing was pasted".into(),
                ));
            }
            if held != text {
                return Err(PushError::Unreachable(
                    "waiting for Codex to show its composer for an earlier prompt".into(),
                ));
            }
            return Err(PushError::Held(
                "Codex is not showing its composer yet (a first-run dialog may be open)".into(),
            ));
        }
        if composer_shown(&inner.tail) {
            self.paste(text)?;
            inner.pasted = Some(text.clone());
            return Ok(receipt);
        }
        let until =
            now.saturating_add(u64::try_from(self.terminal.hold.as_millis()).unwrap_or(u64::MAX));
        inner.held = Some((text.clone(), until));
        Err(PushError::Held(
            "Codex is not showing its composer yet (a first-run dialog may be open)".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    /// The hold the server passes: the orchestrator's role prompt window.
    const HOLD: Duration =
        Duration::from_millis(hotsheet_ticketing::orchestration::ROLE_PROMPT_WINDOW_MS);

    /// A stand-in Codex TUI: records what the adapter types and lets the test move its
    /// clock. Its screens are fed through `observe` as real TUI output would be.
    type Typed = Arc<Mutex<Vec<Vec<u8>>>>;

    fn bootstrap() -> (CodexStartupPush, Typed, Arc<AtomicU64>) {
        let writes = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let recorded = writes.clone();
        let clock = Arc::new(AtomicU64::new(1_000));
        let now = clock.clone();
        let push = CodexStartupPush::new(StartupTerminal {
            write: Box::new(move |bytes| {
                recorded.lock().unwrap().push(bytes);
                Ok(())
            }),
            now_ms: Box::new(move || now.load(Ordering::SeqCst)),
            hold: HOLD,
        });
        (push, writes, clock)
    }

    fn prompt(text: &str) -> PushMessage {
        PushMessage::Prompt {
            text: text.into(),
            banner: None,
        }
    }

    /// A ratatui-like screen: cursor moves and styles around the visible text.
    fn screen(text: &str) -> Vec<u8> {
        format!("\x1b[2J\x1b[1;1H\x1b[2m{text}\x1b[0m\x1b]0;codex\x07\x1b[24;80H").into_bytes()
    }

    const PASTE: &[u8] = b"\x1b[200~one\ntwo\x1b[201~\r";

    #[test]
    fn codex_bootstrap_validates_then_sends_exactly_one_prompt() {
        let (push, writes, _) = bootstrap();
        assert!(!push.observe(&screen("Ask Codex to do anything")));
        assert!(matches!(
            push.message(&PushMessage::Command {
                command: "test".into()
            }),
            Err(PushError::Unsupported(_))
        ));
        assert!(matches!(
            push.message(&prompt("bad\x03")),
            Err(PushError::Invalid(_))
        ));
        let first = push.message(&prompt("one\ntwo")).unwrap();
        assert_eq!(first.mechanism, MECHANISM);
        assert!(!first.confirmed);
        assert!(matches!(
            push.message(&prompt("repeat")),
            Err(PushError::Unreachable(_))
        ));
        assert_eq!(*writes.lock().unwrap(), vec![PASTE.to_vec()]);
    }

    /// HS2-4R5MNJ transition matrix with a stand-in TUI that shows its first-run dialogs
    /// first and its composer last: no paste while any dialog is up, exactly one paste
    /// when the composer appears, and the delivery read as delivered only after it.
    #[test]
    fn hs2_4r5mnj_a_prompt_is_held_behind_first_run_dialogs_and_pasted_once_at_the_composer() {
        let (push, writes, _) = bootstrap();
        // Launched: nothing drawn yet. The orchestrator's prompt is held, not delivered.
        assert!(matches!(
            push.message(&prompt("one\ntwo")),
            Err(PushError::Held(_))
        ));
        for dialog in [
            "Update available! 0.167.1 -> 0.168.0  1. Update now  2. Skip",
            "Trust this folder? Codex can read, edit and run files here.",
            "1 hook is new or changed. Hooks need review",
            "Ask Codex to do anything  Waiting for startup",
        ] {
            assert!(!push.observe(&screen(dialog)), "{dialog}");
            // Asked again while a dialog is up: still held, still not typed.
            assert!(matches!(
                push.message(&prompt("one\ntwo")),
                Err(PushError::Held(_))
            ));
            assert!(writes.lock().unwrap().is_empty(), "pasted into: {dialog}");
        }
        // The composer appears (split across reads): exactly one paste.
        assert!(!push.observe(b"\x1b[2J\x1b[20;3H\x1b[2mAsk Codex"));
        assert!(push.observe(b" to do anything\x1b[0m"));
        assert_eq!(*writes.lock().unwrap(), vec![PASTE.to_vec()]);
        // More output, and the retry that records it: delivered, nothing typed again.
        assert!(!push.observe(&screen("Ask Codex to do anything")));
        let receipt = push.message(&prompt("one\ntwo")).unwrap();
        assert!(!receipt.confirmed);
        assert_eq!(push.delivered_prompt().as_deref(), Some("one\ntwo"));
        assert!(matches!(
            push.message(&prompt("other")),
            Err(PushError::Unreachable(_))
        ));
        assert_eq!(writes.lock().unwrap().len(), 1);
    }

    /// HS2-4R5MNJ: a composer already on screen takes the prompt at once; a dialog drawn
    /// after the composer holds it again.
    #[test]
    fn hs2_4r5mnj_the_latest_screen_decides() {
        let (push, writes, _) = bootstrap();
        push.observe(&screen("Ask Codex to do anything"));
        push.observe(&screen("Trust this folder?"));
        assert!(matches!(
            push.message(&prompt("one\ntwo")),
            Err(PushError::Held(_))
        ));
        assert!(writes.lock().unwrap().is_empty());
        assert!(push.observe(&screen("Ask Codex to do anything")));
        assert_eq!(*writes.lock().unwrap(), vec![PASTE.to_vec()]);

        let (ready, writes, _) = bootstrap();
        ready.observe(&screen("Ask Codex to do anything"));
        assert!(ready.message(&prompt("one\ntwo")).is_ok());
        assert_eq!(*writes.lock().unwrap(), vec![PASTE.to_vec()]);
    }

    /// HS2-4R5MNJ: a TUI that never shows its composer within the hold is reported as not
    /// reached, and nothing is pasted into the dialog it shows.
    #[test]
    fn hs2_4r5mnj_a_composer_that_never_appears_gets_no_paste() {
        let (push, writes, clock) = bootstrap();
        assert!(matches!(
            push.message(&prompt("one\ntwo")),
            Err(PushError::Held(_))
        ));
        push.observe(&screen("Trust this folder?"));
        clock.fetch_add(
            u64::try_from(HOLD.as_millis()).unwrap() + 1,
            Ordering::SeqCst,
        );
        // The composer shows after the hold ended: too late, nothing is typed.
        assert!(!push.observe(&screen("Ask Codex to do anything")));
        assert!(writes.lock().unwrap().is_empty());
        assert_eq!(push.delivered_prompt(), None);
        // Asked once more after the hold: the session can take it now, so it is pasted.
        assert!(push.message(&prompt("one\ntwo")).is_ok());
        assert_eq!(writes.lock().unwrap().len(), 1);

        let (expired, writes, clock) = bootstrap();
        assert!(matches!(
            expired.message(&prompt("x")),
            Err(PushError::Held(_))
        ));
        clock.fetch_add(
            u64::try_from(HOLD.as_millis()).unwrap() + 1,
            Ordering::SeqCst,
        );
        assert!(matches!(
            expired.message(&prompt("x")),
            Err(PushError::Unreachable(_))
        ));
        assert!(writes.lock().unwrap().is_empty());
    }

    #[test]
    fn hs2_4r5mnj_screens_are_read_without_terminal_controls() {
        assert_eq!(
            printable(b"\x1b[1;1H\x1b[2mAsk\x1b[0m Codex\x1b]0;title\x07!\x1b]8;;u\x1b\\x\r\n"),
            "Ask Codex!x\n"
        );
        assert!(composer_shown(
            "Trust this folder? ... Ask Codex to do anything"
        ));
        assert!(!composer_shown(
            "Ask Codex to do anything ... Update available!"
        ));
        assert!(!composer_shown("Hooks need review"));
        assert!(!composer_shown(""));
    }
}
