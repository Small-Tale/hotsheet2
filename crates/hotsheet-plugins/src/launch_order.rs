//! Which provider a launch starts on (HS2-3WZT3W, HS2-1D2JED, HS2-XYX602).
//!
//! The saved provider order (the default, then its backups), each provider with its own saved
//! settings. A launch the person did not point at a provider walks that order, skipping a
//! provider the machine's capacity record shows Limited until its reset passes; Degraded and
//! Unknown are tried, because a launch a person started is how recovery is confirmed. When every
//! provider is Limited the default starts anyway, since the reading may be stale (CHOICE 7 of
//! HS2-1D2JED). Shared by the server's default launches and the CLI's `launch`, `trigger` and
//! `work` without a tool argument.

use hotsheet_ticketing::orchestration::{CapacityEntry, CapacityState, SignalSupport, status_for};
use serde::Serialize;

use crate::{AiProviderDefaults, AiToolDefaults, AiToolDescriptor};

/// One provider to try, with the settings it starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchProvider {
    pub tool: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    pub is_preferred: bool,
}

/// The saved provider order starting at `preferred`, each installed provider with its own saved
/// settings (else its manifest defaults). `overrides` (model, effort) apply to `preferred` only.
/// Shared by command delivery (HS2-3WZT3W) and default launches (HS2-1D2JED).
pub fn ordered_providers(
    preferred: &str,
    overrides: (Option<String>, Option<String>),
    saved: &AiToolDefaults,
    installed: &[AiToolDescriptor],
) -> Vec<LaunchProvider> {
    let mut candidates: Vec<LaunchProvider> = Vec::new();
    for id in std::iter::once(preferred).chain(saved.ordered_tools().skip(1)) {
        let Some(descriptor) = installed
            .iter()
            .find(|tool| tool.id.eq_ignore_ascii_case(id))
        else {
            continue;
        };
        if candidates
            .iter()
            .any(|candidate| candidate.tool == descriptor.id)
        {
            continue;
        }
        let settings = saved
            .providers
            .get(&descriptor.id)
            .cloned()
            .unwrap_or_else(|| {
                if descriptor.id == saved.tool {
                    AiProviderDefaults {
                        model: saved.model.clone(),
                        effort: saved.effort.clone(),
                        permission_mode: saved.permission_mode.clone(),
                    }
                } else {
                    AiProviderDefaults::default()
                }
            });
        let is_preferred = id.eq_ignore_ascii_case(preferred);
        let (model_override, effort_override) = if is_preferred {
            overrides.clone()
        } else {
            (None, None)
        };
        candidates.push(LaunchProvider {
            tool: descriptor.id.clone(),
            model: model_override
                .or(settings.model)
                .or_else(|| descriptor.default_model.clone()),
            effort: effort_override
                .or(settings.effort)
                .or_else(|| descriptor.default_effort.clone()),
            permission_mode: crate::effective_permission_mode(
                descriptor,
                settings.permission_mode.as_deref(),
            ),
            is_preferred,
        });
    }
    candidates
}

/// A provider the launch passed over, and why.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SkippedProvider {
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
pub struct LaunchOutcome {
    pub skipped: Vec<SkippedProvider>,
    /// Every provider looked limited, so the default started anyway.
    pub all_limited: bool,
}

/// The providers to try, in order, and those skipped before trying.
#[derive(Debug, PartialEq, Eq)]
pub struct LaunchOrder {
    pub candidates: Vec<LaunchProvider>,
    pub outcome: LaunchOutcome,
}

/// The saved order for a launch without a named provider: Limited providers are skipped (and
/// recorded) until their reset passes, unless every provider is Limited.
pub fn ordered_launch_providers(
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

/// HS2-NAR3Y0: one provider of the saved order with the capacity reading the default-launch
/// walk uses, so the client can name the next available provider for a blocked chat or a limit
/// halt, and hide that offer once the provider reads Available again.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProviderAvailability {
    pub tool: String,
    /// `available`, `limited`, `degraded` or `unknown` ([`CapacityState::code`]).
    pub state: &'static str,
    /// When a limited provider's limit resets, in Unix milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
}

/// The saved order (default first, then its backups; installed providers only), each with its
/// machine capacity reading at `now_ms`. A Limited reading whose reset has passed reads as the
/// record's later state, exactly as [`ordered_launch_providers`] sees it.
pub fn launch_availability(
    saved: &AiToolDefaults,
    installed: &[AiToolDescriptor],
    entries: &[CapacityEntry],
    now_ms: u64,
) -> Vec<ProviderAvailability> {
    ordered_providers(&saved.tool, (None, None), saved, installed)
        .into_iter()
        .map(|provider| {
            let state = status_for(
                entries,
                &provider.tool,
                None,
                SignalSupport::default(),
                None,
                now_ms,
            )
            .state;
            ProviderAvailability {
                tool: provider.tool,
                state: state.code(),
                until_ms: match state {
                    CapacityState::Limited { until_ms } => Some(until_ms),
                    _ => None,
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AiProviderDefaults;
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

    #[test]
    fn hs2_nar3y0_availability_lists_the_saved_order_with_each_reading() {
        let installed = [
            descriptor("codex"),
            descriptor("claude"),
            descriptor("gemini"),
        ];
        let entries = [limited("claude", NOW + 60_000)];
        let readings = launch_availability(&saved(), &installed, &entries, NOW);
        assert_eq!(
            readings,
            [
                ProviderAvailability {
                    tool: "claude".into(),
                    state: "limited",
                    until_ms: Some(NOW + 60_000),
                },
                ProviderAvailability {
                    tool: "codex".into(),
                    state: "unknown",
                    until_ms: None,
                },
                ProviderAvailability {
                    tool: "gemini".into(),
                    state: "unknown",
                    until_ms: None,
                },
            ]
        );
        // Once the reset passes the provider no longer reads Limited (the maintainer's note).
        let later = launch_availability(&saved(), &installed, &entries, NOW + 61_000);
        assert_ne!(later[0].state, "limited");
        assert_eq!(later[0].until_ms, None);
    }

    #[test]
    fn hs2_nar3y0_availability_skips_uninstalled_providers() {
        let readings = launch_availability(&saved(), &[descriptor("gemini")], &[], NOW);
        assert_eq!(
            readings.iter().map(|r| r.tool.as_str()).collect::<Vec<_>>(),
            ["gemini"]
        );
        assert!(launch_availability(&saved(), &[], &[], NOW).is_empty());
    }
}
