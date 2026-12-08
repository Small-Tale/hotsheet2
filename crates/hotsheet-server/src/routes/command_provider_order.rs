use hotsheet_plugins::{AiProviderDefaults, AiToolDefaults, AiToolDescriptor};
use hotsheet_ticketing::{Settings, commands::CommandDefinition};

use crate::routes::permissions;
use crate::{ApiError, AppState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommandProvider {
    pub tool: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    pub is_preferred: bool,
}

pub(super) async fn command_providers(
    state: &AppState,
    settings: &Settings,
    command: &CommandDefinition,
) -> Result<Vec<CommandProvider>, ApiError> {
    let installed = permissions::discovered_ai_tools_off_runtime(state, false).await;
    Ok(permissions::configured_ai_defaults(state, settings)?
        .or_else(|| hotsheet_plugins::default_ai_settings(&installed))
        .map_or_else(Vec::new, |saved| {
            ordered_command_providers(command, &saved, &installed)
        }))
}

/// Retain the saved preference when discovery omits it, so command overrides
/// stay with the provider they were configured for.
pub(super) fn ordered_command_providers(
    command: &CommandDefinition,
    saved: &AiToolDefaults,
    installed: &[AiToolDescriptor],
) -> Vec<CommandProvider> {
    let preferred = command
        .tool
        .as_deref()
        .map(str::trim)
        .filter(|tool| !tool.is_empty())
        .unwrap_or(&saved.tool);
    ordered_providers(
        preferred,
        (command.model.clone(), command.effort.clone()),
        saved,
        installed,
    )
}

/// The saved provider order starting at `preferred`, each installed provider with its own saved
/// settings (else its manifest defaults). `overrides` (model, effort) apply to `preferred` only.
/// Shared by command delivery (HS2-3WZT3W) and default launches (HS2-1D2JED).
pub(super) fn ordered_providers(
    preferred: &str,
    overrides: (Option<String>, Option<String>),
    saved: &AiToolDefaults,
    installed: &[AiToolDescriptor],
) -> Vec<CommandProvider> {
    let mut candidates: Vec<CommandProvider> = Vec::new();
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
        candidates.push(CommandProvider {
            tool: descriptor.id.clone(),
            model: model_override
                .or(settings.model)
                .or_else(|| descriptor.default_model.clone()),
            effort: effort_override
                .or(settings.effort)
                .or_else(|| descriptor.default_effort.clone()),
            permission_mode: hotsheet_plugins::effective_permission_mode(
                descriptor,
                settings.permission_mode.as_deref(),
            ),
            is_preferred,
        });
    }
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn command(tool: Option<&str>) -> CommandDefinition {
        serde_json::from_value(json!({
            "id": "review",
            "title": "Review",
            "kind": "ai",
            "tool": tool,
            "model": "command-model",
            "effort": "command-effort",
        }))
        .unwrap()
    }

    fn descriptor(id: &str) -> AiToolDescriptor {
        AiToolDescriptor {
            id: id.into(),
            default_model: Some(format!("{id}-default")),
            ..Default::default()
        }
    }

    #[test]
    fn hs2_3wzt3w_unavailable_preferred_does_not_assign_its_overrides_to_backups() {
        let saved = AiToolDefaults {
            tool: "preferred".into(),
            fallback_tools: vec!["second".into(), "SECOND".into(), "third".into()],
            providers: [(
                "second".into(),
                AiProviderDefaults {
                    model: Some("second-saved".into()),
                    effort: Some("medium".into()),
                    ..Default::default()
                },
            )]
            .into(),
            ..Default::default()
        };
        let candidates = ordered_command_providers(
            &command(None),
            &saved,
            &[descriptor("third"), descriptor("second")],
        );
        assert_eq!(
            candidates
                .iter()
                .map(|candidate| candidate.tool.as_str())
                .collect::<Vec<_>>(),
            ["second", "third"]
        );
        assert_eq!(candidates[0].model.as_deref(), Some("second-saved"));
        assert_eq!(candidates[0].effort.as_deref(), Some("medium"));
        assert_eq!(candidates[1].model.as_deref(), Some("third-default"));
    }

    #[test]
    fn hs2_3wzt3w_explicit_preference_leads_saved_backups_without_duplicates() {
        let saved = AiToolDefaults {
            tool: "primary".into(),
            fallback_tools: vec!["backup".into(), "explicit".into()],
            ..Default::default()
        };
        let candidates = ordered_command_providers(
            &command(Some(" Explicit ")),
            &saved,
            &[
                descriptor("primary"),
                descriptor("backup"),
                descriptor("explicit"),
            ],
        );
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].tool, "explicit");
        assert_eq!(candidates[0].model.as_deref(), Some("command-model"));
        assert_eq!(candidates[1].tool, "backup");
        assert_eq!(candidates[1].effort, None);
    }
}
