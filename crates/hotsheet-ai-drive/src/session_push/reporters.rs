//! The `SessionStart` report fields this crate's tools add from their hook environment
//! (`docs/13` §13.12), registered with the host's tool-neutral
//! `hotsheet_aitools::session_push::report_fields` (HS2-THVXSE, moved from the CLI).
//!
//! - Codex queues messages per `CODEX_HOME`, so the server can reach the session only
//!   through the home it runs under (HS2-FKM97G). Unset means the default home.
//! - Claude exports its session inbox (socket path and per-session token) to hooks; the
//!   report adds both plus the Claude version (HS2-M15CHN). The token stays in server memory
//!   and is never served back.

use hotsheet_aitools::session_push::{SessionReporter, TOOL_HOME_FIELD, TOOL_VERSION_FIELD};

use super::claude::{SOCKET_FIELD, claude_version_from_env};

/// The report field for the session's messaging credential.
const TOKEN_FIELD: &str = "messaging_token";

pub(super) struct CodexReporter;

impl SessionReporter for CodexReporter {
    fn agent(&self) -> &'static str {
        "codex"
    }

    fn fields(&self, env: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
        env("CODEX_HOME")
            .filter(|home| !home.trim().is_empty())
            .map(|home| (TOOL_HOME_FIELD, home))
            .into_iter()
            .collect()
    }
}

pub(super) struct ClaudeReporter;

impl SessionReporter for ClaudeReporter {
    fn agent(&self) -> &'static str {
        "claude"
    }

    fn fields(&self, env: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
        let Some(socket) =
            env("CLAUDE_CODE_MESSAGING_SOCKET").filter(|socket| !socket.trim().is_empty())
        else {
            return Vec::new();
        };
        let mut fields = vec![(SOCKET_FIELD, socket)];
        if let Some(token) = env("CLAUDE_CODE_MESSAGING_TOKEN").filter(|token| !token.is_empty()) {
            fields.push((TOKEN_FIELD, token));
        }
        if let Some(version) = claude_version_from_env(
            env("AI_AGENT").as_deref(),
            env("CLAUDE_CODE_EXECPATH").as_deref(),
        ) {
            fields.push((TOOL_VERSION_FIELD, version));
        }
        fields
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |key| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
        }
    }

    #[test]
    fn hs2_thvxse_codex_reports_its_home_only_when_set() {
        assert_eq!(
            CodexReporter.fields(&env(&[("CODEX_HOME", "/synthetic/codex-home")])),
            [(TOOL_HOME_FIELD, "/synthetic/codex-home".to_string())]
        );
        assert!(
            CodexReporter
                .fields(&env(&[("CODEX_HOME", "  ")]))
                .is_empty()
        );
        assert!(CodexReporter.fields(&env(&[])).is_empty());
    }

    #[test]
    fn hs2_thvxse_claude_reports_its_inbox_token_and_version() {
        let all = env(&[
            ("CLAUDE_CODE_MESSAGING_SOCKET", "/synthetic/inbox.sock"),
            ("CLAUDE_CODE_MESSAGING_TOKEN", "synthetic-token"),
            ("AI_AGENT", "claude-code_2-1-302_agent"),
        ]);
        assert_eq!(
            ClaudeReporter.fields(&all),
            [
                (SOCKET_FIELD, "/synthetic/inbox.sock".to_string()),
                (TOKEN_FIELD, "synthetic-token".to_string()),
                (TOOL_VERSION_FIELD, "2.1.302".to_string()),
            ]
        );
        // No socket: nothing else is reported either.
        assert!(
            ClaudeReporter
                .fields(&env(&[
                    ("CLAUDE_CODE_MESSAGING_SOCKET", " "),
                    ("CLAUDE_CODE_MESSAGING_TOKEN", "synthetic-token"),
                ]))
                .is_empty()
        );
        assert_eq!(
            ClaudeReporter.fields(&env(&[
                ("CLAUDE_CODE_MESSAGING_SOCKET", "/synthetic/inbox.sock"),
                ("CLAUDE_CODE_MESSAGING_TOKEN", ""),
            ])),
            [(SOCKET_FIELD, "/synthetic/inbox.sock".to_string())]
        );
    }
}
