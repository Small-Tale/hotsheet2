//! The documented Claude Code status-line JSON, reduced to its numeric readings.

use std::collections::BTreeMap;

use hotsheet_aitools::ai_drive_plugin::AiDriveRoute;
use hotsheet_aitools::status_line::{StatusLineReader, StatusLineReport};
use hotsheet_ticketing::provider_usage::session::{
    ContextTokenUsage, GatewaySpendLimit, GatewaySpendPeriod, SessionContextUsage,
    SessionUsageObservation,
};
use hotsheet_ticketing::provider_usage::{
    AllowanceBucket, AllowanceWindow, SubscriptionAllowance, UsageAvailability,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::UsageReaders;

/// Each permitted report field has a typed value. The session id is solely a route binding.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeStatusLineReport {
    pub session_id: String,
    pub observed_at_ms: u64,
    five_hour: Option<AllowanceWindow>,
    seven_day: Option<AllowanceWindow>,
    gateway_spend: Option<GatewaySpendLimit>,
    context: Option<SessionContextUsage>,
}

impl ClaudeStatusLineReport {
    pub fn into_observation(self) -> SessionUsageObservation {
        let windows: BTreeMap<_, _> =
            [("five_hour", self.five_hour), ("seven_day", self.seven_day)]
                .into_iter()
                .filter_map(|(name, window)| window.map(|window| (name.to_owned(), window)))
                .collect();
        let buckets = if windows.is_empty() {
            BTreeMap::new()
        } else {
            BTreeMap::from([(
                "claude_code".into(),
                AllowanceBucket {
                    windows,
                    credits: None,
                },
            )])
        };
        SessionUsageObservation {
            observed_at_ms: self.observed_at_ms,
            subscription: SubscriptionAllowance {
                buckets,
                reset_credits: None,
            },
            gateway_spend: self.gateway_spend,
            context: self.context,
        }
    }
}

/// HS2-62M866: a non-turn authentication status check proves that Claude recognizes
/// the selected native directory. It does not export authentication method, email,
/// raw output or provider errors. A logged-out profile can still be opened for login.
pub fn verify_native_profile(program: &std::path::Path, expected: &std::path::Path) -> bool {
    if !hotsheet_aitools::ai_tool_probes_enabled() {
        return false;
    }
    let Ok(workspace) = hotsheet_aitools::probe::probe_workspace() else {
        return false;
    };
    let mut command = hotsheet_ticketing::git::launch_resolved(
        program,
        std::env::var_os("PATH").as_deref(),
        Some(workspace.path()),
    );
    command
        .args(["auth", "status"])
        .env("CLAUDE_CONFIG_DIR", expected)
        .current_dir(workspace.path());
    let Ok(output) = hotsheet_aitools::probe::run_probe(&mut command) else {
        return false;
    };
    matches!(output.status.code(), Some(0 | 1)) && profile_home_matches(&output.stdout, expected)
}

fn profile_home_matches(input: &[u8], expected: &std::path::Path) -> bool {
    serde_json::from_slice::<Value>(input)
        .ok()
        .and_then(|value| {
            value
                .get("configDirectory")?
                .as_str()
                .map(std::path::PathBuf::from)
        })
        .filter(|directory| directory.is_absolute())
        .and_then(|directory| hotsheet_sync::paths::canonicalize(directory).ok())
        .is_some_and(|directory| directory == expected && directory.is_dir())
}

/// Claude Code's status line as the host's [`StatusLineReader`] (HS2-RR7J5R), registered
/// by [`crate::install`] for the `claude` tool.
pub(crate) struct ClaudeStatusLine;

impl StatusLineReader for ClaudeStatusLine {
    fn tool(&self) -> &'static str {
        "claude"
    }

    fn report_body(
        &self,
        route: Option<&AiDriveRoute>,
        input: &[u8],
        observed_at_ms: u64,
    ) -> Option<Vec<u8>> {
        let report =
            UsageReaders::admitted(route).parse_claude_status_line(input, observed_at_ms)?;
        serde_json::to_vec(&report).ok()
    }

    fn decode(&self, body: Value) -> Result<StatusLineReport, String> {
        let report: ClaudeStatusLineReport =
            serde_json::from_value(body).map_err(|error| error.to_string())?;
        Ok(StatusLineReport {
            session_id: report.session_id.clone(),
            observation: report.into_observation(),
        })
    }

    fn verify_native_profile(&self, program: &std::path::Path, expected: &std::path::Path) -> bool {
        verify_native_profile(program, expected)
    }
}

pub fn parse_status_line(input: &[u8], observed_at_ms: u64) -> Option<ClaudeStatusLineReport> {
    let input: Value = serde_json::from_slice(input).ok()?;
    let session_id = input["session_id"].as_str().filter(|id| {
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })?;
    let limits = &input["rate_limits"];
    Some(ClaudeStatusLineReport {
        session_id: session_id.to_owned(),
        observed_at_ms,
        five_hour: window(&limits["five_hour"], 5 * 60, observed_at_ms),
        seven_day: window(&limits["seven_day"], 7 * 24 * 60, observed_at_ms),
        gateway_spend: spend(&limits["spend_limit"], observed_at_ms),
        context: context(&input["context_window"], observed_at_ms),
    })
}

fn window(value: &Value, duration_minutes: u64, observed_at_ms: u64) -> Option<AllowanceWindow> {
    Some(AllowanceWindow {
        availability: UsageAvailability::Available,
        percent_remaining: Some(100.0 - percentage(&value["used_percentage"])?),
        duration_minutes: Some(duration_minutes),
        resets_at_ms: reset_ms(value),
        observed_at_ms,
    })
}

fn spend(value: &Value, observed_at_ms: u64) -> Option<GatewaySpendLimit> {
    let used_percentage = nonnegative(&value["used_percentage"]);
    let used_usd = nonnegative(&value["used_usd"]);
    let limit_usd = nonnegative(&value["limit_usd"]);
    if used_percentage.is_none() && used_usd.is_none() && limit_usd.is_none() {
        return None;
    }
    let period = match value["period"].as_str() {
        Some("daily") => Some(GatewaySpendPeriod::Daily),
        Some("weekly") => Some(GatewaySpendPeriod::Weekly),
        Some("monthly") => Some(GatewaySpendPeriod::Monthly),
        _ => None,
    };
    Some(GatewaySpendLimit {
        availability: UsageAvailability::Available,
        observed_at_ms,
        used_percentage,
        resets_at_ms: reset_ms(value),
        used_usd,
        limit_usd,
        period,
    })
}

fn context(value: &Value, observed_at_ms: u64) -> Option<SessionContextUsage> {
    let used_percentage = percentage(&value["used_percentage"]);
    let remaining_percentage = percentage(&value["remaining_percentage"]);
    let total_input_tokens = value["total_input_tokens"].as_u64();
    let total_output_tokens = value["total_output_tokens"].as_u64();
    let current_usage = context_tokens(&value["current_usage"]);
    if used_percentage.is_none()
        && remaining_percentage.is_none()
        && total_input_tokens.unwrap_or_default() == 0
        && total_output_tokens.unwrap_or_default() == 0
        && current_usage.is_none()
    {
        return None;
    }
    Some(SessionContextUsage {
        observed_at_ms,
        availability: UsageAvailability::Available,
        context_window_tokens: value["context_window_size"]
            .as_u64()
            .filter(|size| *size > 0),
        used_tokens: None,
        used_percentage,
        remaining_percentage,
        total_input_tokens,
        total_output_tokens,
        current_usage,
    })
}

fn context_tokens(value: &Value) -> Option<ContextTokenUsage> {
    let input_tokens = value["input_tokens"].as_u64();
    let output_tokens = value["output_tokens"].as_u64();
    let cache_creation_input_tokens = value["cache_creation_input_tokens"].as_u64();
    let cache_read_input_tokens = value["cache_read_input_tokens"].as_u64();
    [
        input_tokens,
        output_tokens,
        cache_creation_input_tokens,
        cache_read_input_tokens,
    ]
    .into_iter()
    .flatten()
    .any(|count| count > 0)
    .then_some(ContextTokenUsage {
        input_tokens,
        output_tokens,
        cache_creation_input_tokens,
        cache_read_input_tokens,
    })
}

fn reset_ms(value: &Value) -> Option<u64> {
    value["resets_at"].as_u64()?.checked_mul(1_000)
}

fn percentage(value: &Value) -> Option<f64> {
    nonnegative(value).filter(|percent| *percent <= 100.0)
}

fn nonnegative(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|number| number.is_finite() && *number >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_rr7j5r_the_registered_reader_posts_and_decodes_the_same_report() {
        use hotsheet_aitools::status_line;
        crate::install();
        let input = serde_json::json!({
            "session_id": "synthetic-session",
            "session_name": "never published",
            "rate_limits": {"five_hour": {"used_percentage": 25, "resets_at": 1_700_000_000}},
            "context_window": {"context_window_size": 200_000, "used_percentage": 10}
        })
        .to_string();
        let body = status_line::report_body("claude", None, input.as_bytes(), 1_700).unwrap();
        // The body is the typed report itself, byte for byte, with no input text.
        let typed = parse_status_line(input.as_bytes(), 1_700).unwrap();
        assert_eq!(body, serde_json::to_vec(&typed).unwrap());
        assert!(!String::from_utf8_lossy(&body).contains("never published"));
        let decoded =
            status_line::decode("claude", serde_json::from_slice(&body).unwrap()).unwrap();
        assert_eq!(decoded.session_id, "synthetic-session");
        assert_eq!(decoded.observation, typed.into_observation());
        // Not a status line, an unknown field, or another tool: nothing is reported.
        assert_eq!(
            status_line::report_body("claude", None, b"not json", 1),
            None
        );
        let mut extra: Value = serde_json::from_slice(&body).unwrap();
        extra["account"] = "synthetic".into();
        assert!(status_line::decode("claude", extra).is_err());
        assert_eq!(
            status_line::report_body("other", None, input.as_bytes(), 1),
            None
        );
    }

    #[test]
    fn hs2_62m866_claude_auth_status_proves_only_the_expected_native_directory() {
        let fixture = tempfile::tempdir().unwrap();
        let expected = hotsheet_sync::paths::canonicalize(fixture.path()).unwrap();
        let other = tempfile::tempdir().unwrap();
        for value in [
            serde_json::json!({"loggedIn":true}),
            serde_json::json!({"configDirectory":"relative"}),
            serde_json::json!({"configDirectory":other.path()}),
        ] {
            assert!(!profile_home_matches(
                value.to_string().as_bytes(),
                &expected
            ));
        }
        let response = serde_json::json!({"configDirectory":expected,"loggedIn":false,"email":"synthetic@example.invalid"});
        assert!(profile_home_matches(
            response.to_string().as_bytes(),
            &expected
        ));
    }

    fn parse(value: Value) -> ClaudeStatusLineReport {
        parse_status_line(&serde_json::to_vec(&value).unwrap(), 10_000).unwrap()
    }

    #[test]
    fn hs2_b93v1h_reads_only_documented_values_and_tracks_each_reset() {
        let report = parse(serde_json::json!({
            "session_id": "session-a",
            "session_name": "private session label",
            "transcript_path": "private path",
            "account": "private account label",
            "context_window": {
                "context_window_size": 200000,
                "total_input_tokens": 15500,
                "total_output_tokens": 1200,
                "used_percentage": 8,
                "remaining_percentage": null,
                "current_usage": {"input_tokens": 8500, "cache_read_input_tokens": 2000}
            },
            "rate_limits": {
                "five_hour": {"used_percentage": 100, "resets_at": 12},
                "seven_day": {"used_percentage": 0, "resets_at": 20},
                "spend_limit": {
                    "used_percentage": 105.25, "resets_at": 15,
                    "used_usd": 31.2, "limit_usd": 30.0, "period": "monthly"
                }
            }
        }));
        let wire = serde_json::to_string(&report).unwrap();
        assert!(!wire.contains("private"));
        let mut observation = report.into_observation();
        observation.refresh_availability(12_000);
        let windows = &observation.subscription.buckets["claude_code"].windows;
        assert_eq!(windows["five_hour"].availability, UsageAvailability::Stale);
        assert_eq!(windows["five_hour"].percent_remaining, Some(0.0));
        assert_eq!(
            windows["seven_day"].availability,
            UsageAvailability::Available
        );
        assert_eq!(windows["seven_day"].percent_remaining, Some(100.0));
        let spend = observation.gateway_spend.as_ref().unwrap();
        assert_eq!(spend.used_percentage, Some(105.25));
        assert_eq!(spend.used_usd, Some(31.2));
        assert_eq!(spend.limit_usd, Some(30.0));
        assert_eq!(spend.period, Some(GatewaySpendPeriod::Monthly));
        let context = observation.context.as_ref().unwrap();
        assert_eq!(context.total_input_tokens, Some(15_500));
        assert_eq!(context.remaining_percentage, None);
        assert_eq!(
            context
                .current_usage
                .as_ref()
                .unwrap()
                .cache_read_input_tokens,
            Some(2_000)
        );
        observation.refresh_availability(10_000 + 15 * 60 * 1_000);
        assert_eq!(
            observation.context.unwrap().availability,
            UsageAvailability::Stale
        );
        assert_eq!(
            observation.gateway_spend.unwrap().availability,
            UsageAvailability::Stale
        );
    }

    #[test]
    fn hs2_b93v1h_missing_windows_and_uninitialized_context_are_absent() {
        let initial = parse(serde_json::json!({
            "session_id": "session-b",
            "context_window": {
                "context_window_size": 200000, "total_input_tokens": 0, "total_output_tokens": 0,
                "used_percentage": null, "current_usage": null
            }
        }))
        .into_observation();
        assert!(initial.subscription.is_empty());
        assert!(initial.context.is_none());
        assert!(initial.gateway_spend.is_none());
        let sparse = parse(serde_json::json!({
            "session_id": "session-b",
            "rate_limits": {
                "five_hour": {"used_percentage": "unavailable"},
                "seven_day": {"used_percentage": 6},
                "spend_limit": {"used_percentage": 1, "period": "unexpected raw provider text"}
            }
        }))
        .into_observation();
        assert_eq!(sparse.subscription.buckets["claude_code"].windows.len(), 1);
        assert!(
            sparse.subscription.buckets["claude_code"]
                .windows
                .contains_key("seven_day")
        );
        let spend = sparse.gateway_spend.unwrap();
        assert_eq!(spend.used_usd, None);
        assert_eq!(spend.limit_usd, None);
        assert_eq!(spend.period, None);
        assert!(parse_status_line(br#"{"session_name":"not an identity"}"#, 10_000).is_none());
    }
}
