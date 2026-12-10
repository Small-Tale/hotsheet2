//! A plugin's stderr is its log (docs/38 §38.5, HS2-C5XDRN). The host reads it a bounded
//! line at a time, redacts the secrets it sent the plugin and common credential shapes,
//! rate-limits what reaches `tracing`, and keeps the last lines for error reports.

use std::collections::{BTreeSet, VecDeque};
use std::io::{self, BufRead};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::connection::lock;

/// Lines of plugin stderr kept for error reports.
pub(crate) const STDERR_TAIL_LINES: usize = 20;
/// Bytes kept from one stderr line; the rest of the line is read and discarded.
pub(crate) const STDERR_LINE_MAX: usize = 500;
/// Lines logged at once before the rate limit applies.
const LOG_BURST: f64 = 100.0;
/// Lines logged per second once the burst is spent.
const LOG_PER_SECOND: f64 = 20.0;
/// Shorter values are not redacted by value, so ordinary text is not mangled.
const MIN_SECRET_LEN: usize = 4;
const REDACTED: &str = "[redacted]";

/// The secret values the host has sent one plugin process.
#[derive(Default)]
pub(crate) struct Secrets(Mutex<BTreeSet<String>>);

impl Secrets {
    /// Remembers values before they are sent, so an echo is redacted.
    pub(crate) fn remember<'a>(&self, values: impl IntoIterator<Item = &'a str>) {
        let mut secrets = lock(&self.0);
        for value in values {
            if value.len() >= MIN_SECRET_LEN {
                secrets.insert(value.to_string());
            }
        }
    }

    /// Removes remembered values and credential shapes from `text`.
    pub(crate) fn redact(&self, text: &str) -> String {
        let secrets = lock(&self.0);
        redact(text, secrets.iter().map(String::as_str))
    }
}

/// Redacts each of `secrets` by value, then credential shapes such as `Bearer …`,
/// `token=…` and `password: …`.
pub(crate) fn redact<'a>(text: &str, secrets: impl IntoIterator<Item = &'a str>) -> String {
    let mut secrets: Vec<&str> = secrets.into_iter().collect();
    // Longest first, so a secret containing another is removed whole.
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let mut text = text.to_string();
    for secret in secrets {
        if secret.len() >= MIN_SECRET_LEN && text.contains(secret) {
            text = text.replace(secret, REDACTED);
        }
    }
    redact_shapes(&text)
}

/// Words that introduce a credential value after `=` or `:`.
const KEYWORDS: &[&str] = &[
    "token", "password", "passwd", "secret", "api_key", "api-key", "apikey",
];
/// Authorization schemes whose next word is a credential.
const SCHEMES: &[&str] = &["bearer", "basic"];

fn redact_shapes(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for scheme in SCHEMES {
        for (start, _) in lower.match_indices(scheme) {
            // A scheme follows a header or field separator, never ordinary prose.
            let before = bytes[..start]
                .iter()
                .rev()
                .find(|&&b| b != b' ' && b != b'\t');
            if !matches!(before, None | Some(b':' | b'=' | b'"' | b'\'')) {
                continue;
            }
            let mut at = start + scheme.len();
            let spaces = skip_spaces(bytes, at);
            if spaces == at {
                continue;
            }
            at = spaces;
            let end = value_end(bytes, at);
            if end > at {
                ranges.push((at, end));
            }
        }
    }
    for keyword in KEYWORDS {
        for (start, _) in lower.match_indices(keyword) {
            let mut at = start + keyword.len();
            if bytes.get(at).is_some_and(|b| b.is_ascii_alphanumeric()) {
                continue;
            }
            if matches!(bytes.get(at), Some(b'"' | b'\'')) {
                at += 1;
            }
            at = skip_spaces(bytes, at);
            if !matches!(bytes.get(at), Some(b'=' | b':')) {
                continue;
            }
            at = skip_spaces(bytes, at + 1);
            if matches!(bytes.get(at), Some(b'"' | b'\'')) {
                at += 1;
            }
            // `Authorization: Bearer …` is handled by the scheme; keep the scheme word.
            let scheme = SCHEMES
                .iter()
                .find(|scheme| lower[at..].starts_with(**scheme))
                .map(|scheme| scheme.len());
            if let Some(len) = scheme
                && bytes.get(at + len) == Some(&b' ')
            {
                continue;
            }
            let end = value_end(bytes, at);
            if end > at {
                ranges.push((at, end));
            }
        }
    }
    if ranges.is_empty() {
        return text.to_string();
    }
    ranges.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (start, end) in ranges {
        if start < copied {
            continue; // overlaps a range already redacted
        }
        out.push_str(&text[copied..start]);
        out.push_str(REDACTED);
        copied = end;
    }
    out.push_str(&text[copied..]);
    out
}

fn skip_spaces(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at) == Some(&b' ') || bytes.get(at) == Some(&b'\t') {
        at += 1;
    }
    at
}

/// The end of a credential value: up to whitespace, a quote or a separator. Every stop
/// byte is ASCII, so the range ends on a character boundary.
fn value_end(bytes: &[u8], mut at: usize) -> usize {
    while let Some(&byte) = bytes.get(at) {
        if byte.is_ascii_whitespace() || matches!(byte, b'"' | b'\'' | b'&' | b',' | b';') {
            break;
        }
        at += 1;
    }
    at
}

/// Reads one line, keeping at most `max` bytes and discarding the rest of the line
/// without buffering it. Returns `false` at the end of input.
pub(crate) fn read_bounded_line(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    max: usize,
) -> io::Result<bool> {
    line.clear();
    let mut read_any = false;
    loop {
        let buffer = match reader.fill_buf() {
            Ok(buffer) => buffer,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if buffer.is_empty() {
            return Ok(read_any);
        }
        read_any = true;
        let newline = buffer.iter().position(|&b| b == b'\n');
        let chunk = &buffer[..newline.unwrap_or(buffer.len())];
        let room = max.saturating_sub(line.len());
        line.extend_from_slice(&chunk[..chunk.len().min(room)]);
        let used = newline.map_or(buffer.len(), |at| at + 1);
        reader.consume(used);
        if newline.is_some() {
            return Ok(true);
        }
    }
}

/// Text for a line read by [`read_bounded_line`]; a character cut at the cap is dropped.
pub(crate) fn line_text(line: &[u8]) -> String {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    match std::str::from_utf8(line) {
        Ok(text) => text.to_string(),
        Err(e) if e.error_len().is_none() => {
            String::from_utf8_lossy(&line[..e.valid_up_to()]).into_owned()
        }
        Err(_) => String::from_utf8_lossy(line).into_owned(),
    }
}

/// A token bucket for one process's log lines.
pub(crate) struct LogRate {
    tokens: f64,
    last: Instant,
    dropped: u64,
}

impl LogRate {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            tokens: LOG_BURST,
            last: now,
            dropped: 0,
        }
    }

    /// `Some(dropped)` when a line may be logged, with the lines dropped since the last
    /// logged one; `None` when this line is dropped.
    pub(crate) fn admit(&mut self, now: Instant) -> Option<u64> {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = self.last.max(now);
        self.tokens = (self.tokens + elapsed * LOG_PER_SECOND).min(LOG_BURST);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            Some(std::mem::take(&mut self.dropped))
        } else {
            self.dropped += 1;
            None
        }
    }
}

/// Where one process's stderr lines go: redacted, kept in the error tail, and logged
/// within the rate limit.
pub(crate) struct StderrSink {
    secrets: Arc<Secrets>,
    tail: Arc<Mutex<VecDeque<String>>>,
    rate: LogRate,
}

impl StderrSink {
    pub(crate) fn new(
        secrets: Arc<Secrets>,
        tail: Arc<Mutex<VecDeque<String>>>,
        now: Instant,
    ) -> Self {
        Self {
            secrets,
            tail,
            rate: LogRate::new(now),
        }
    }

    /// Keeps the redacted line in the tail and returns the text to log, if any.
    pub(crate) fn accept(&mut self, line: &str, now: Instant) -> Option<String> {
        let line = self.secrets.redact(line);
        {
            let mut tail = lock(&self.tail);
            if tail.len() == STDERR_TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(line.clone());
        }
        match self.rate.admit(now)? {
            0 => Some(line),
            dropped => Some(format!("({dropped} stderr lines dropped) {line}")),
        }
    }
}

/// The `; last stderr: …` suffix for error messages, redacted again for secrets the
/// host learned after a line was read.
pub(crate) fn tail_suffix(tail: &Mutex<VecDeque<String>>, secrets: &Secrets) -> String {
    let tail = lock(tail);
    if tail.is_empty() {
        String::new()
    } else {
        let joined = tail.iter().cloned().collect::<Vec<_>>().join(" | ");
        format!("; last stderr: {}", secrets.redact(&joined))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Read};
    use std::time::Duration;

    use super::*;

    #[test]
    fn hs2_c5xdrn_an_endless_line_stays_bounded() {
        let endless = io::repeat(b'x').take(64 << 20);
        let mut reader = BufReader::new(endless);
        let mut line = Vec::new();
        assert!(read_bounded_line(&mut reader, &mut line, STDERR_LINE_MAX).unwrap());
        assert_eq!(line.len(), STDERR_LINE_MAX);
        assert!(
            line.capacity() < 4 * STDERR_LINE_MAX,
            "the buffer stays near the cap, not the input size: {}",
            line.capacity()
        );
        assert!(!read_bounded_line(&mut reader, &mut line, STDERR_LINE_MAX).unwrap());

        // Lines after a long one, a final unterminated line, and a cut character.
        let input = format!("{}\nnext\r\n{}é\nlast", "y".repeat(600), "z".repeat(4));
        let mut reader = BufReader::with_capacity(16, input.as_bytes());
        let mut lines = Vec::new();
        while read_bounded_line(&mut reader, &mut line, 5).unwrap() {
            lines.push(line_text(&line));
        }
        assert_eq!(lines, ["yyyyy", "next", "zzzz", "last"]);
    }

    #[test]
    fn hs2_c5xdrn_secrets_and_credential_shapes_are_redacted() {
        let secrets = Secrets::default();
        secrets.remember(["synthetic-value-0001", "abc", "synthetic-value"]);
        assert_eq!(
            secrets.redact("got synthetic-value-0001 and synthetic-value; abc stays"),
            "got [redacted] and [redacted]; abc stays"
        );
        for (input, expected) in [
            (
                "Authorization: Bearer sk-synthetic.1",
                "Authorization: Bearer [redacted]",
            ),
            (
                "authorization: basic dXNlcjpwYXNz",
                "authorization: basic [redacted]",
            ),
            (
                "GET /x?access_token=s1&page=2",
                "GET /x?access_token=[redacted]&page=2",
            ),
            ("token=abc123", "token=[redacted]"),
            (
                r#"{"password": "hunter-2", "user": "a"}"#,
                r#"{"password": "[redacted]", "user": "a"}"#,
            ),
            ("client_secret: s3", "client_secret: [redacted]"),
            ("X-Api-Key: k1", "X-Api-Key: [redacted]"),
        ] {
            assert_eq!(redact(input, []), expected, "{input}");
        }
        for ordinary in [
            "token count 3",
            "tokens: 12",
            "the bearer of news",
            "plain progress 50%",
            "naïve text",
        ] {
            assert_eq!(redact(ordinary, []), ordinary);
        }
    }

    #[test]
    fn hs2_c5xdrn_a_burst_is_rate_limited() {
        let start = Instant::now();
        let tail: Arc<Mutex<VecDeque<String>>> = Arc::default();
        let mut sink = StderrSink::new(Arc::default(), tail.clone(), start);
        let logged = (0..250)
            .filter_map(|n| sink.accept(&format!("line {n}"), start))
            .count();
        assert_eq!(logged, 100);
        let kept: Vec<String> = lock(&tail).iter().cloned().collect();
        assert_eq!(kept.len(), STDERR_TAIL_LINES);
        assert_eq!(kept.last().map(String::as_str), Some("line 249"));
        assert_eq!(kept.first().map(String::as_str), Some("line 230"));

        let later = start + Duration::from_secs(1);
        assert_eq!(
            sink.accept("after", later).as_deref(),
            Some("(150 stderr lines dropped) after")
        );
        assert_eq!(sink.accept("next", later).as_deref(), Some("next"));
    }
}
