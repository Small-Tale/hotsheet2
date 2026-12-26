//! HS2-1V5KRJ: a Codex app-server turn's provider limit and whether it came before any work.
//!
//! The shapes follow the app-server schema `codex app-server generate-json-schema` writes
//! (codex-cli 0.177.0). A failed `turn/completed` carries `turn.error`, a `TurnError
//! {message, codexErrorInfo?}`; the `error` notification carries the same `TurnError` plus
//! `willRetry`. `CodexErrorInfo` `usageLimitExceeded` and `rateLimitExceeded` are the two
//! limits. No live limit capture exists; `tests/fixtures/codex-0.177.0-turn-limit-schema.json`
//! is assembled from that schema.
//!
//! A limit is `refused_before_execution` only when no routed notification of the turn showed
//! work: any item other than the prompt's own `userMessage` or a `hookPrompt`, any item delta,
//! a plan or diff update, or token usage with output tokens. Unknown items count as work, so
//! a new protocol item can never make a turn that worked look refused.

use hotsheet_ticketing::sync_ai::{ProviderLimit, ProviderLimitKind};
use serde_json::Value;

/// Items that are not work: the prompt itself, and hook prompts that run on every submission.
const NOT_WORK_ITEMS: &[&str] = &["userMessage", "hookPrompt"];

/// A classified limit failure: the `error_type` the halt path accepts, and the limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LimitFailure {
    pub error_type: &'static str,
    pub limit: ProviderLimit,
}

/// Tracks one turn's work and final non-retrying error across its notifications.
#[derive(Debug, Default)]
pub(crate) struct CodexTurnLimit {
    worked: bool,
    /// `codexErrorInfo` of the last `error` notification that Codex will not retry.
    final_error_info: Option<Value>,
}

impl CodexTurnLimit {
    /// Observe one notification. Notifications for another thread or turn are ignored.
    pub(crate) fn observe(&mut self, notification: &Value, thread_id: &str, turn_id: Option<&str>) {
        let Some(method) = notification.get("method").and_then(Value::as_str) else {
            return;
        };
        let Some(params) = routed(notification, thread_id, turn_id) else {
            return;
        };
        match method {
            "error" => {
                if params.get("willRetry").and_then(Value::as_bool) == Some(false) {
                    self.final_error_info = params
                        .get("error")
                        .and_then(|error| error.get("codexErrorInfo"))
                        .filter(|info| !info.is_null())
                        .cloned();
                }
            }
            "item/started" | "item/completed" => {
                if params.get("item").is_none_or(item_is_work) {
                    self.worked = true;
                }
            }
            "turn/plan/updated" | "turn/diff/updated" => self.worked = true,
            "thread/tokenUsage/updated" => {
                let output = params
                    .pointer("/tokenUsage/last/outputTokens")
                    .and_then(Value::as_u64);
                if output.is_some_and(|tokens| tokens > 0) {
                    self.worked = true;
                }
            }
            other if other.starts_with("item/") => self.worked = true,
            _ => {}
        }
    }

    /// Classify a failed `turn/completed` `turn` object. `None` when the failure is not a
    /// typed usage or rate limit.
    pub(crate) fn classify_failure(&self, turn: &Value) -> Option<LimitFailure> {
        let items_show_work = turn
            .get("items")
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(item_is_work));
        let info = turn
            .get("error")
            .and_then(|error| error.get("codexErrorInfo"))
            .filter(|info| !info.is_null())
            .or(self.final_error_info.as_ref())?;
        let (variant, detail) = match info {
            Value::String(variant) => (variant.as_str(), None),
            Value::Object(map) if map.len() == 1 => {
                let (variant, detail) = map.iter().next()?;
                (variant.as_str(), Some(detail))
            }
            _ => return None,
        };
        let (error_type, kind) = match variant {
            "usageLimitExceeded" | "usage_limit_exceeded" => {
                ("usage_limit_exceeded", ProviderLimitKind::UsageLimit)
            }
            "rateLimitExceeded" | "rate_limit_exceeded" => {
                ("rate_limit_exceeded", ProviderLimitKind::RateLimit)
            }
            _ => return None,
        };
        // The v2 schema sends unit variants. Codex's core protocol can attach a reset in
        // seconds to the usage variant; keep it when present.
        let resets_at_ms = detail
            .and_then(|detail| detail.get("resetsAt").or_else(|| detail.get("resets_at")))
            .and_then(Value::as_u64)
            .and_then(|seconds| seconds.checked_mul(1_000));
        Some(LimitFailure {
            error_type,
            limit: ProviderLimit {
                kind,
                resets_at_ms,
                refused_before_execution: !self.worked && !items_show_work,
            },
        })
    }
}

/// The params of a notification routed to this thread and, when known, this turn.
fn routed<'a>(
    notification: &'a Value,
    thread_id: &str,
    turn_id: Option<&str>,
) -> Option<&'a Value> {
    let params = notification.get("params")?;
    if params.get("threadId").and_then(Value::as_str) != Some(thread_id) {
        return None;
    }
    if let Some(want) = turn_id
        && params.get("turnId").and_then(Value::as_str) != Some(want)
    {
        return None;
    }
    Some(params)
}

/// Whether a `ThreadItem` is work. An item with no readable type counts as work.
fn item_is_work(item: &Value) -> bool {
    item.get("type")
        .and_then(Value::as_str)
        .is_none_or(|kind| !NOT_WORK_ITEMS.contains(&kind))
}

#[cfg(test)]
#[path = "turn_limit_tests.rs"]
mod tests;
