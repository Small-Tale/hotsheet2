//! HS2-XYX602: `launch`, `trigger` and `work` without a tool argument.
//!
//! A named tool is an explicit pick and never falls back (CHOICE 1 and 4 of HS2-1D2JED).
//! Omitting it walks the saved provider order with backups
//! ([`hotsheet_plugins::launch_order`]), the same order the server's default AI sessions use,
//! and the command prints which tool started and why any earlier one was passed over.

use anyhow::{Result, anyhow};
use hotsheet_plugins::launch_order::{LaunchOrder, LaunchOutcome, LaunchProvider, SkippedProvider};

/// The tool a default launch started, the value its preparation returned, and how it was chosen.
pub struct Started<T> {
    pub provider: LaunchProvider,
    pub prepared: T,
    pub outcome: LaunchOutcome,
}

/// Prepare the first candidate `prepare` accepts, recording each one it could not prepare as
/// `failed` and moving on to the next. Fails with every provider's error when none starts.
pub fn start_first<T>(
    order: LaunchOrder,
    mut prepare: impl FnMut(&LaunchProvider) -> Result<T>,
) -> Result<Started<T>> {
    let LaunchOrder {
        candidates,
        mut outcome,
    } = order;
    if candidates.is_empty() {
        return Err(anyhow!(
            "no AI tool that this command can start is installed; install one or name a tool"
        ));
    }
    for provider in candidates {
        match prepare(&provider) {
            Ok(prepared) => {
                return Ok(Started {
                    provider,
                    prepared,
                    outcome,
                });
            }
            Err(error) => outcome.skipped.push(SkippedProvider {
                tool: provider.tool.clone(),
                reason: "failed",
                until_ms: None,
                message: Some(format!("{error:#}")),
            }),
        }
    }
    let reasons = outcome
        .skipped
        .iter()
        .map(|skipped| match &skipped.message {
            Some(message) => format!("{}: {message}", skipped.tool),
            None => format!("{}: {}", skipped.tool, skipped.reason),
        })
        .collect::<Vec<_>>()
        .join("; ");
    Err(anyhow!(
        "no AI tool in the saved order could start ({reasons})"
    ))
}

/// The lines a default launch prints: one per provider passed over, then the one that started.
/// `name` maps a tool id to its display name; `reset` formats a limit's reset time.
pub fn report_lines(
    outcome: &LaunchOutcome,
    started: &str,
    name: impl Fn(&str) -> String,
    reset: impl Fn(u64) -> String,
) -> Vec<String> {
    let mut lines = outcome
        .skipped
        .iter()
        .map(|skipped| {
            let tool = name(&skipped.tool);
            match (skipped.reason, skipped.until_ms, &skipped.message) {
                ("limited", Some(until_ms), _) => {
                    format!(
                        "{tool} is at its usage limit until {}; skipped it.",
                        reset(until_ms)
                    )
                }
                ("limited", None, _) => format!("{tool} is at its usage limit; skipped it."),
                (_, _, Some(message)) => format!("{tool} could not start: {message}"),
                _ => format!("{tool} could not start."),
            }
        })
        .collect::<Vec<_>>();
    let started = name(started);
    lines.push(if outcome.all_limited {
        format!("Every AI tool looks limited. Started {started} anyway; it may stop at its limit.")
    } else {
        format!("Started {started} from the saved AI tool order.")
    });
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(tool: &str) -> LaunchProvider {
        LaunchProvider {
            tool: tool.into(),
            model: None,
            effort: None,
            permission_mode: None,
            is_preferred: false,
        }
    }

    fn order(tools: &[&str]) -> LaunchOrder {
        LaunchOrder {
            candidates: tools.iter().map(|tool| provider(tool)).collect(),
            outcome: LaunchOutcome::default(),
        }
    }

    fn upper(tool: &str) -> String {
        tool.to_uppercase()
    }

    #[test]
    fn hs2_xyx602_starts_the_first_candidate_that_prepares() {
        let mut tried = Vec::new();
        let started = start_first(order(&["claude", "codex", "gemini"]), |provider| {
            tried.push(provider.tool.clone());
            if provider.tool == "claude" {
                Err(anyhow!("not set up"))
            } else {
                Ok(provider.tool.len())
            }
        })
        .unwrap();
        assert_eq!(tried, ["claude", "codex"]);
        assert_eq!(started.provider.tool, "codex");
        assert_eq!(started.prepared, 5);
        assert_eq!(
            started.outcome.skipped,
            [SkippedProvider {
                tool: "claude".into(),
                reason: "failed",
                until_ms: None,
                message: Some("not set up".into()),
            }]
        );
    }

    #[test]
    fn hs2_xyx602_names_every_failure_when_nothing_starts() {
        let error = start_first(order(&["claude", "codex"]), |provider| {
            Err::<(), _>(anyhow!("{} broke", provider.tool))
        })
        .err()
        .unwrap()
        .to_string();
        assert!(error.contains("claude: claude broke"), "{error}");
        assert!(error.contains("codex: codex broke"), "{error}");
    }

    #[test]
    fn hs2_xyx602_refuses_when_no_candidate_is_installed() {
        let error = start_first(order(&[]), |_| Ok(()))
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("name a tool"), "{error}");
    }

    #[test]
    fn hs2_xyx602_reports_each_skip_then_the_started_tool() {
        let outcome = LaunchOutcome {
            skipped: vec![
                SkippedProvider {
                    tool: "claude".into(),
                    reason: "limited",
                    until_ms: Some(42),
                    message: None,
                },
                SkippedProvider {
                    tool: "gemini".into(),
                    reason: "failed",
                    until_ms: None,
                    message: Some("not set up".into()),
                },
            ],
            all_limited: false,
        };
        assert_eq!(
            report_lines(&outcome, "codex", upper, |ms| format!("t{ms}")),
            [
                "CLAUDE is at its usage limit until t42; skipped it.",
                "GEMINI could not start: not set up",
                "Started CODEX from the saved AI tool order.",
            ]
        );
    }

    #[test]
    fn hs2_xyx602_warns_when_every_tool_looks_limited() {
        let outcome = LaunchOutcome {
            skipped: vec![SkippedProvider {
                tool: "codex".into(),
                reason: "limited",
                until_ms: None,
                message: None,
            }],
            all_limited: true,
        };
        assert_eq!(
            report_lines(&outcome, "claude", upper, |_| unreachable!()),
            [
                "CODEX is at its usage limit; skipped it.",
                "Every AI tool looks limited. Started CLAUDE anyway; it may stop at its limit.",
            ]
        );
    }
}
