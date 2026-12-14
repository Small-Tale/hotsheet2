//! Resolve CLI AI defaults across project, machine and discovered tools.

use super::{discovered_ai_tools, settings_for_cli};
use anyhow::Result;
use std::path::Path;

/// A saved AI default from one scope, kept only while it still names an installed tool.
fn saved_ai_defaults(
    settings: &hotsheet_ticketing::Settings,
    scope: hotsheet_ticketing::Scope,
    tools: &[hotsheet_plugins::AiToolDescriptor],
) -> Result<Option<hotsheet_plugins::AiToolDefaults>> {
    Ok(stored_ai_defaults(settings, scope)?
        .map(|defaults| hotsheet_plugins::sanitize_ai_defaults(tools, defaults))
        .filter(|defaults| hotsheet_plugins::validate_ai_defaults(tools, defaults).is_ok()))
}

/// The AI defaults stored in one scope, unvalidated.
pub(super) fn stored_ai_defaults(
    settings: &hotsheet_ticketing::Settings,
    scope: hotsheet_ticketing::Scope,
) -> Result<Option<hotsheet_plugins::AiToolDefaults>> {
    Ok(settings
        .get("ai.defaults", scope)?
        .and_then(hotsheet_plugins::ai_defaults_from_storage))
}

/// The settings file and scope an `ai-settings` write targets.
pub(super) fn ai_settings_target(
    store: &Path,
    cwd: &Path,
    global: bool,
) -> (hotsheet_ticketing::Settings, hotsheet_ticketing::Scope) {
    if global {
        (
            hotsheet_ticketing::Settings::new(store),
            hotsheet_ticketing::Scope::Global,
        )
    } else {
        (
            settings_for_cli(store, cwd),
            hotsheet_ticketing::Scope::Local,
        )
    }
}

/// The effective AI defaults: this project's machine-local choice (HS2-SW5S13), else the
/// machine-wide fallback, else the discovered default tool. `global` reads only the fallback.
pub(super) fn effective_ai_defaults(
    store: &Path,
    cwd: &Path,
    global: bool,
) -> Result<hotsheet_plugins::AiToolDefaults> {
    let tools = discovered_ai_tools();
    let project = (!global).then(|| settings_for_cli(store, cwd));
    effective_ai_defaults_in(store, project.as_ref(), &tools)
}

/// [`effective_ai_defaults`] for already-discovered `tools`, reading the project's choice from
/// `project` settings when given.
pub(super) fn effective_ai_defaults_in(
    store: &Path,
    project: Option<&hotsheet_ticketing::Settings>,
    tools: &[hotsheet_plugins::AiToolDescriptor],
) -> Result<hotsheet_plugins::AiToolDefaults> {
    let project = match project {
        Some(settings) => saved_ai_defaults(settings, hotsheet_ticketing::Scope::Local, tools)?,
        None => None,
    };
    let saved = match project {
        Some(defaults) => Some(defaults),
        None => saved_ai_defaults(
            &hotsheet_ticketing::Settings::new(store),
            hotsheet_ticketing::Scope::Global,
            tools,
        )?,
    };
    saved
        .or_else(|| hotsheet_plugins::default_ai_settings(tools))
        .ok_or_else(|| anyhow::anyhow!("no drivable AI tools are installed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_plugins::AiToolDescriptor;
    use hotsheet_ticketing::{Scope, Settings};

    #[test]
    fn hs2_za3w7q_project_defaults_take_precedence_and_filter_missing_backups() {
        let temp = tempfile::tempdir().unwrap();
        let project = Settings::for_project(temp.path());
        project
            .set(
                "ai.defaults",
                serde_json::json!({"tool": ["project-tool", "missing-tool", "backup-tool"]}),
                Scope::Local,
            )
            .unwrap();
        let tools = ["discovery-first", "project-tool", "backup-tool"].map(|id| AiToolDescriptor {
            id: id.into(),
            ..Default::default()
        });

        let chosen = effective_ai_defaults_in(temp.path(), Some(&project), &tools).unwrap();
        assert_eq!(chosen.tool, "project-tool");
        assert_eq!(chosen.fallback_tools, ["backup-tool"]);
        let saved = stored_ai_defaults(&project, Scope::Local).unwrap().unwrap();
        assert_eq!(saved.fallback_tools, ["missing-tool", "backup-tool"]);
    }
}
