//! HS2-1D2JED: which provider a new default AI session starts on.
//!
//! A launch the person did not point at a provider walks the saved provider order (the default,
//! then its backups), each with its own saved settings. A provider the machine's capacity record
//! shows Limited is skipped until its reset passes; Degraded and Unknown are tried, because a
//! launch a person started is how recovery is confirmed. When every provider is Limited the
//! default starts anyway, since the reading may be stale (the maintainer's CHOICE 7).

use axum::http::StatusCode;
use hotsheet_plugins::{AiToolDefaults, AiToolDescriptor};
use hotsheet_ticketing::Settings;
use hotsheet_ticketing::orchestration::{
    CapacityEntry, CapacityState, SignalSupport, ToolCapacityRegistry, status_for,
};
use serde::Serialize;

use super::command_provider_order::{CommandProvider, ordered_providers};
use super::permissions;
use crate::{ApiError, AppState};

/// The request value that asks the server to choose (HS2-1D2JED).
pub(crate) const DEFAULT_LAUNCH_TOOL: &str = "default";

/// A provider the launch passed over, and why.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SkippedProvider {
    pub tool: String,
    /// `limited` (its capacity record is limited) or `failed` (it could not be prepared).
    pub reason: &'static str,
    /// When a limited provider's limit resets, in Unix milliseconds, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// A preparation failure's message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// How a default launch chose its provider; the started tool is the session's own.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct LaunchOutcome {
    pub skipped: Vec<SkippedProvider>,
    /// Every provider looked limited, so the default started anyway.
    pub all_limited: bool,
}

/// The providers to try, in order, and those skipped before trying.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LaunchOrder {
    pub candidates: Vec<CommandProvider>,
    pub outcome: LaunchOutcome,
}

pub(crate) fn ordered_launch_providers(
    saved: &AiToolDefaults,
    installed: &[AiToolDescriptor],
    entries: &[CapacityEntry],
    now_ms: u64,
) -> LaunchOrder {
    let ordered = ordered_providers(&saved.tool, (None, None), saved, installed);
    let mut outcome = LaunchOutcome::default();
    let mut candidates = Vec::new();
    for provider in &ordered {
        let status = status_for(
            entries,
            &provider.tool,
            None,
            SignalSupport::default(),
            None,
            now_ms,
        );
        if let CapacityState::Limited { until_ms } = status.state {
            outcome.skipped.push(SkippedProvider {
                tool: provider.tool.clone(),
                reason: "limited",
                until_ms: Some(until_ms),
                message: None,
            });
        } else {
            candidates.push(provider.clone());
        }
    }
    if candidates.is_empty()
        && let Some(first) = ordered.into_iter().next()
    {
        outcome.all_limited = true;
        outcome.skipped.retain(|skipped| skipped.tool != first.tool);
        candidates.push(first);
    }
    LaunchOrder {
        candidates,
        outcome,
    }
}

/// The launch order for `settings`' saved providers on this machine: installed tools, the saved
/// order and each provider's capacity record. `None` when no AI tool is installed.
pub(crate) async fn launch_plan(
    state: &AppState,
    settings: &Settings,
) -> Result<Option<LaunchOrder>, ApiError> {
    let installed = permissions::discovered_ai_tools_off_runtime(state, false).await;
    let Some(saved) = permissions::configured_ai_defaults(state, settings)?
        .or_else(|| hotsheet_plugins::default_ai_settings(&installed))
    else {
        return Ok(None);
    };
    let entries = ToolCapacityRegistry::new(state.machine_home())
        .entries()
        .unwrap_or_default();
    Ok(Some(ordered_launch_providers(
        &saved,
        &installed,
        &entries,
        permissions::now_ms(),
    )))
}

/// Start the first candidate `start` accepts, recording each one it could not prepare as
/// `failed`. A conflict (409: the caller's launch window passed, or the session already exists)
/// is the request's answer, not the provider's, so it ends the walk.
pub(crate) async fn launch_first<T, F, Fut>(
    order: LaunchOrder,
    mut start: F,
) -> Result<(T, LaunchOutcome), ApiError>
where
    F: FnMut(CommandProvider) -> Fut,
    Fut: std::future::Future<Output = Result<T, ApiError>>,
{
    let LaunchOrder {
        candidates,
        mut outcome,
    } = order;
    let mut last_error = None;
    for candidate in candidates {
        let tool = candidate.tool.clone();
        match start(candidate).await {
            Ok(started) => return Ok((started, outcome)),
            Err(error) if error.status == StatusCode::CONFLICT => return Err(error),
            Err(error) => {
                outcome.skipped.push(SkippedProvider {
                    tool,
                    reason: "failed",
                    until_ms: None,
                    message: Some(error.message.clone()),
                });
                last_error = Some(error);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| {
        ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "no AI tool is installed")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_plugins::AiProviderDefaults;
    use hotsheet_ticketing::orchestration::{LimitSignal, SignalKind, apply_signal};

    const NOW: u64 = 1_800_000_000_000;

    fn descriptor(id: &str) -> AiToolDescriptor {
        AiToolDescriptor {
            id: id.into(),
            default_model: Some(format!("{id}-default")),
            ..Default::default()
        }
    }

    fn saved() -> AiToolDefaults {
        AiToolDefaults {
            tool: "claude".into(),
            model: Some("claude-saved".into()),
            fallback_tools: vec!["codex".into(), "gemini".into()],
            providers: [(
                "codex".to_string(),
                AiProviderDefaults {
                    model: Some("codex-saved".into()),
                    effort: Some("high".into()),
                    permission_mode: None,
                },
            )]
            .into(),
            ..Default::default()
        }
    }

    fn limited(tool: &str, until_ms: u64) -> CapacityEntry {
        let (entry, _) = apply_signal(
            None,
            &LimitSignal {
                tool: tool.into(),
                account: None,
                kind: SignalKind::UsageLimit,
                at_ms: NOW - 1_000,
                resets_at_ms: Some(until_ms),
                cost_cents: None,
                session: None,
            },
        );
        entry
    }

    fn tools(order: &LaunchOrder) -> Vec<&str> {
        order.candidates.iter().map(|c| c.tool.as_str()).collect()
    }

    #[test]
    fn walks_the_saved_order_with_each_providers_own_settings() {
        let installed = [
            descriptor("codex"),
            descriptor("claude"),
            descriptor("gemini"),
        ];
        let order = ordered_launch_providers(&saved(), &installed, &[], NOW);
        assert_eq!(tools(&order), ["claude", "codex", "gemini"]);
        assert_eq!(order.candidates[0].model.as_deref(), Some("claude-saved"));
        assert_eq!(order.candidates[1].model.as_deref(), Some("codex-saved"));
        assert_eq!(order.candidates[1].effort.as_deref(), Some("high"));
        assert_eq!(order.candidates[2].model.as_deref(), Some("gemini-default"));
        assert_eq!(order.outcome, LaunchOutcome::default());
    }

    #[test]
    fn skips_an_uninstalled_provider_and_a_limited_one_until_it_resets() {
        let installed = [descriptor("claude"), descriptor("gemini")];
        let entries = [limited("claude", NOW + 60_000)];
        let order = ordered_launch_providers(&saved(), &installed, &entries, NOW);
        assert_eq!(tools(&order), ["gemini"]);
        assert_eq!(
            order.outcome.skipped,
            [SkippedProvider {
                tool: "claude".into(),
                reason: "limited",
                until_ms: Some(NOW + 60_000),
                message: None,
            }]
        );
        // Once the reset passes the provider is tried again, first (the maintainer's note).
        let later = ordered_launch_providers(&saved(), &installed, &entries, NOW + 61_000);
        assert_eq!(tools(&later), ["claude", "gemini"]);
        assert!(later.outcome.skipped.is_empty());
    }

    #[test]
    fn starts_the_default_anyway_when_every_provider_is_limited() {
        let installed = [descriptor("claude"), descriptor("codex")];
        let entries = [
            limited("claude", NOW + 60_000),
            limited("codex", NOW + 120_000),
        ];
        let order = ordered_launch_providers(&saved(), &installed, &entries, NOW);
        assert_eq!(tools(&order), ["claude"]);
        assert!(order.outcome.all_limited);
        assert_eq!(order.outcome.skipped.len(), 1);
        assert_eq!(order.outcome.skipped[0].tool, "codex");
    }

    #[test]
    fn has_nothing_to_try_without_an_installed_provider() {
        let order = ordered_launch_providers(&saved(), &[], &[], NOW);
        assert!(order.candidates.is_empty());
        assert!(!order.outcome.all_limited);
    }
}
