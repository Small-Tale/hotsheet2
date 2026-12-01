//! The bounded Codex App Server account activity read (HS2-R9N7D0).

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use hotsheet_ticketing::provider_usage::UsageAvailability;
use hotsheet_ticketing::provider_usage::account_activity::{
    AccountTokenActivity, AccountTokenSummary, DailyTokenUsage,
};
use serde_json::{Value, json};
use time::{Date, format_description::well_known::Iso8601};

use super::{CodexAppServer, now_ms};
use crate::codex::RpcReply;

const MAX_DAILY_BUCKETS: usize = 400;

impl CodexAppServer {
    /// Refresh activity after a native event, keeping the existing account observation
    /// intact when the auth generation changed or the read transiently failed.
    pub fn refresh_account_token_activity(
        &self,
        scope_sequence: u64,
    ) -> Option<AccountTokenActivity> {
        let observations = &self.inner.allowance_observations;
        if observations.last_account_change.load(Ordering::Acquire) > scope_sequence {
            return None;
        }
        let auth = self
            .inner
            .request_reply("account/read", json!({ "refreshToken": false }))
            .ok()?;
        let activity = self.read_account_token_activity(&auth);
        if observations.last_account_change.load(Ordering::Acquire) > scope_sequence
            || activity.availability == UsageAvailability::Unavailable
        {
            return None;
        }
        Some(activity)
    }

    /// Read sanitized usage under the same auth reply as the allowance snapshot.
    pub(super) fn read_account_token_activity(&self, auth: &RpcReply) -> AccountTokenActivity {
        let observations = &self.inner.allowance_observations;
        let unavailable = || AccountTokenActivity::empty(UsageAvailability::Unavailable);
        let unsupported = || AccountTokenActivity::empty(UsageAvailability::Unsupported);
        let Some(account) = auth.body.get("account") else {
            return unavailable();
        };
        if account
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| matches!(kind, "apiKey" | "amazonBedrock" | "gcp"))
        {
            return unsupported();
        }
        // Native account/read can omit the account object for service-backed auth.
        // Let the read-only usage endpoint determine whether those credentials work.
        let Ok(reply) = self
            .inner
            .request_envelope("account/usage/read", Value::Null)
        else {
            return unavailable();
        };
        if observations.last_account_change.load(Ordering::Acquire) > auth.allowance_sequence {
            return unavailable();
        }
        if reply.body.pointer("/error/code").and_then(Value::as_i64) == Some(-32601) {
            return unsupported();
        }
        reply
            .body
            .get("result")
            .map_or_else(unavailable, |result| parse_activity(result, now_ms()))
    }
}

fn parse_activity(result: &Value, observed_at_ms: u64) -> AccountTokenActivity {
    let counters = result.get("summary").unwrap_or(&Value::Null);
    let count = |field| counters.get(field).and_then(Value::as_u64);
    let summary = AccountTokenSummary {
        lifetime_tokens: count("lifetimeTokens"),
        peak_daily_tokens: count("peakDailyTokens"),
        longest_running_turn_seconds: count("longestRunningTurnSec"),
        current_streak_days: count("currentStreakDays"),
        longest_streak_days: count("longestStreakDays"),
    };
    let daily_usage_buckets = result
        .get("dailyUsageBuckets")
        .and_then(Value::as_array)
        .and_then(|rows| {
            let mut buckets = BTreeMap::new();
            for row in rows.iter().take(MAX_DAILY_BUCKETS) {
                let Some(date) = row.get("startDate").and_then(Value::as_str) else {
                    continue;
                };
                if date.len() == 10
                    && let Ok(parsed) = Date::parse(date, &Iso8601::DATE)
                    && parsed.to_string() == date
                    && let Some(tokens) = row.get("tokens").and_then(Value::as_u64)
                {
                    buckets.insert(parsed, tokens);
                }
            }
            if buckets.is_empty() && !rows.is_empty() {
                return None;
            }
            Some(
                buckets
                    .into_iter()
                    .map(|(date, tokens)| DailyTokenUsage {
                        start_date: date.to_string(),
                        tokens,
                    })
                    .collect(),
            )
        });
    let available = summary != AccountTokenSummary::default() || daily_usage_buckets.is_some();
    AccountTokenActivity {
        availability: if available {
            UsageAvailability::Available
        } else {
            UsageAvailability::Unavailable
        },
        observed_at_ms: available.then_some(observed_at_ms),
        summary,
        daily_usage_buckets,
    }
}

#[cfg(test)]
mod tests {
    use hotsheet_sync::LockExt;
    use serde_json::json;

    use crate::codex::scripted::{AllowanceMode, ScriptedDaemon};

    use super::*;

    #[test]
    fn hs2_r9n7d0_activity_preserves_typed_units_and_absence() {
        let value = json!({
            "summary":{"lifetimeTokens":0,"peakDailyTokens":null,"longestRunningTurnSec":31,
                "currentStreakDays":-1,"longestStreakDays":4,"email":"private marker"},
            "dailyUsageBuckets":[{"startDate":"2026-06-19","tokens":10},
                {"startDate":"private marker","tokens":100},{"startDate":"2026-02-30","tokens":4},
                {"startDate":"2026-06-18","tokens":0},{"startDate":"2026-06-20","tokens":null}]
        });
        let mut reading = parse_activity(&value, 10);
        assert_eq!(reading.availability, UsageAvailability::Available);
        assert_eq!(reading.summary.lifetime_tokens, Some(0));
        assert_eq!(reading.summary.peak_daily_tokens, None);
        assert_eq!(reading.summary.longest_running_turn_seconds, Some(31));
        assert_eq!(reading.summary.current_streak_days, None);
        assert_eq!(reading.summary.longest_streak_days, Some(4));
        let rows = reading.daily_usage_buckets.as_ref().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].start_date.as_str(), rows[0].tokens),
            ("2026-06-18", 0)
        );
        assert!(
            !serde_json::to_string(&reading)
                .unwrap()
                .contains("private marker")
        );
        reading.refresh_availability(900_010);
        assert_eq!(reading.availability, UsageAvailability::Stale);
        assert_eq!(
            parse_activity(&json!({"dailyUsageBuckets":[]}), 10).daily_usage_buckets,
            Some(vec![])
        );
        assert_eq!(
            parse_activity(
                &json!({"summary":{"lifetimeTokens":null},"dailyUsageBuckets":null}),
                10
            ),
            AccountTokenActivity::empty(UsageAvailability::Unavailable),
        );
    }

    #[test]
    fn hs2_r9n7d0_account_activity_uses_only_read_calls_and_rejects_auth_races() {
        let cases = [
            (
                AllowanceMode::ChatGpt,
                UsageAvailability::Available,
                true,
                true,
            ),
            (
                AllowanceMode::ServiceIdentity,
                UsageAvailability::Available,
                false,
                true,
            ),
            (
                AllowanceMode::ApiKey,
                UsageAvailability::Unsupported,
                false,
                false,
            ),
            (
                AllowanceMode::OldServer,
                UsageAvailability::Unsupported,
                true,
                true,
            ),
            (
                AllowanceMode::SwitchDuringActivity,
                UsageAvailability::Unavailable,
                true,
                true,
            ),
        ];
        for (mode, expected, request_allowance, request_activity) in cases {
            let (daemon, sent) = ScriptedDaemon::recording_allowance(mode);
            let app = CodexAppServer::connect(daemon).unwrap();
            let reading = app.read_account_readings();
            assert_eq!(reading.activity.availability, expected);
            assert_eq!(
                reading.activity.summary.lifetime_tokens,
                (expected == UsageAvailability::Available).then_some(1000)
            );
            if matches!(mode, AllowanceMode::SwitchDuringActivity) {
                assert!(reading.subscription.allowance.is_empty());
            }
            let sent = sent.lock_or_recover();
            let mut expected_requests = vec!["initialize", "initialized", "account/read"];
            if request_allowance {
                expected_requests.push("account/rateLimits/read");
            }
            if request_activity {
                expected_requests.push("account/usage/read");
            }
            assert_eq!(
                sent.iter()
                    .filter_map(|request| request["method"].as_str())
                    .collect::<Vec<_>>(),
                expected_requests
            );
            assert_eq!(sent[2]["params"]["refreshToken"], false);
        }
    }

    #[test]
    fn hs2_r9n7d0_refresh_cannot_follow_a_different_account_generation() {
        let (daemon, sent) =
            ScriptedDaemon::recording_allowance(AllowanceMode::SwitchDuringActivity);
        let app = CodexAppServer::connect(daemon).unwrap();
        let reading = app.read_account_readings();
        assert_eq!(
            reading.activity.availability,
            UsageAvailability::Unavailable
        );
        let request_count = sent.lock_or_recover().len();
        assert!(
            app.refresh_account_token_activity(reading.subscription.sequence)
                .is_none()
        );
        assert_eq!(sent.lock_or_recover().len(), request_count);

        let (daemon, _) = ScriptedDaemon::recording_allowance(AllowanceMode::ChatGpt);
        let other = CodexAppServer::connect(daemon).unwrap();
        let reading = other.read_account_readings();
        let refreshed = other
            .refresh_account_token_activity(reading.subscription.sequence)
            .unwrap();
        assert_eq!(refreshed.summary.lifetime_tokens, Some(1_000));
    }
}
