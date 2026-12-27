//! **Status-line readings** (HS2-RR7J5R, HS2-B93V1H): the host's tool-neutral contract for a
//! tool whose own status-line command reports a session's allowance, spend and context
//! readings to the Hot Sheet terminal it runs in.
//!
//! The status-line JSON is tool-specific, so each tool's reader is a [`StatusLineReader`]
//! that a first-party plugin crate registers here by tool id (`hotsheet-ai-drive`'s
//! `install()`, which keeps HS2-FDNC72's native in-process fallback). The chained CLI
//! command reduces its input to a report body ([`report_body`]); the server decodes the
//! posted body ([`decode`]) and records its observation. A tool's named native profile is
//! proven by the same reader ([`verify_native_profile`], HS2-62M866), because a status-line
//! report is attributed to that profile. A tool that nothing registered reports nothing.
//!
//! This module never names a tool (HS2-WXBD02).

use std::path::Path;
use std::sync::RwLock;

use hotsheet_sync::RwLockExt;
use hotsheet_ticketing::provider_usage::session::SessionUsageObservation;

use crate::ai_drive_plugin::AiDriveRoute;

/// One decoded status-line report: the tool-native session it is bound to and its
/// numeric readings.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusLineReport {
    pub session_id: String,
    pub observation: SessionUsageObservation,
}

/// One tool's status-line reader, served by a plugin crate.
pub trait StatusLineReader: Send + Sync {
    /// The tool id (plugin id) whose status line this reads.
    fn tool(&self) -> &'static str;

    /// The report body a status-line command posts for `input`, reduced through `route`'s
    /// approved package when it admits one and in process otherwise; `None` when `input`
    /// is not a usable status line.
    fn report_body(
        &self,
        route: Option<&AiDriveRoute>,
        input: &[u8],
        observed_at_ms: u64,
    ) -> Option<Vec<u8>>;

    /// A posted report body, decoded; the error says why the body is not a report.
    fn decode(&self, body: serde_json::Value) -> Result<StatusLineReport, String>;

    /// Whether `program` recognizes `expected` as its selected native profile directory.
    fn verify_native_profile(&self, program: &Path, expected: &Path) -> bool;
}

static READERS: RwLock<Vec<&'static dyn StatusLineReader>> = RwLock::new(Vec::new());

/// Make `reader` available in this process. Registering a tool again keeps the first.
pub fn register(reader: &'static dyn StatusLineReader) {
    let mut readers = READERS.write_or_recover();
    if !readers.iter().any(|known| known.tool() == reader.tool()) {
        readers.push(reader);
    }
}

/// The registered reader for `tool`.
pub fn reader(tool: &str) -> Option<&'static dyn StatusLineReader> {
    READERS
        .read_or_recover()
        .iter()
        .copied()
        .find(|reader| reader.tool() == tool)
}

/// [`StatusLineReader::report_body`] of `tool`'s reader; `None` when none is registered.
pub fn report_body(
    tool: &str,
    route: Option<&AiDriveRoute>,
    input: &[u8],
    observed_at_ms: u64,
) -> Option<Vec<u8>> {
    reader(tool)?.report_body(route, input, observed_at_ms)
}

/// [`StatusLineReader::decode`] of `tool`'s reader.
pub fn decode(tool: &str, body: serde_json::Value) -> Result<StatusLineReport, String> {
    reader(tool)
        .ok_or_else(|| format!("{tool} status-line reports are not available in this build"))?
        .decode(body)
}

/// [`StatusLineReader::verify_native_profile`] of `tool`'s reader; unproven when none is
/// registered.
pub fn verify_native_profile(tool: &str, program: &Path, expected: &Path) -> bool {
    reader(tool).is_some_and(|reader| reader.verify_native_profile(program, expected))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic reader: the body is the input with its session id, and only a directory
    /// called `proven` is a profile.
    struct Echo(&'static str);

    impl StatusLineReader for Echo {
        fn tool(&self) -> &'static str {
            self.0
        }

        fn report_body(
            &self,
            route: Option<&AiDriveRoute>,
            input: &[u8],
            observed_at_ms: u64,
        ) -> Option<Vec<u8>> {
            assert!(route.is_none());
            (!input.is_empty()).then(|| format!("{}:{observed_at_ms}", self.0).into_bytes())
        }

        fn decode(&self, body: serde_json::Value) -> Result<StatusLineReport, String> {
            Ok(StatusLineReport {
                session_id: body["session_id"].as_str().ok_or("no session")?.to_owned(),
                observation: SessionUsageObservation {
                    observed_at_ms: 7,
                    ..Default::default()
                },
            })
        }

        fn verify_native_profile(&self, _program: &Path, expected: &Path) -> bool {
            expected.ends_with("proven")
        }
    }

    #[test]
    fn hs2_rr7j5r_status_line_reads_route_to_the_tool_registered_for_them() {
        let program = Path::new("synthetic-tool");
        // Nothing registered: no body, no report, no proven profile.
        assert_eq!(report_body("first", None, b"{}", 5), None);
        assert_eq!(
            decode("first", serde_json::json!({"session_id": "s"})),
            Err("first status-line reports are not available in this build".into())
        );
        assert!(!verify_native_profile(
            "first",
            program,
            Path::new("proven")
        ));
        register(&Echo("first"));
        register(&Echo("second"));
        assert_eq!(
            report_body("first", None, b"{}", 5),
            Some(b"first:5".to_vec())
        );
        assert_eq!(
            report_body("second", None, b"{}", 6),
            Some(b"second:6".to_vec())
        );
        assert_eq!(report_body("first", None, b"", 5), None);
        assert_eq!(
            decode("second", serde_json::json!({"session_id": "s"}))
                .unwrap()
                .session_id,
            "s"
        );
        assert_eq!(
            decode("second", serde_json::json!({})),
            Err("no session".into())
        );
        assert!(verify_native_profile(
            "first",
            program,
            Path::new("a/proven")
        ));
        assert!(!verify_native_profile(
            "first",
            program,
            Path::new("a/other")
        ));
        assert!(!verify_native_profile(
            "third",
            program,
            Path::new("proven")
        ));
    }
}
