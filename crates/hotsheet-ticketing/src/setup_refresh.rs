//! Whether opening a project refreshes Hot Sheet's generated AI-tool files on its own
//! (HS2-K99RB5).
//!
//! The project-open refresh (HS2-40HZMB) rewrites the managed sections of `AGENTS.md` and
//! `CLAUDE.md`, the bundled skills, and the MCP and hook configuration. This setting chooses
//! how it behaves: `automatic` (the built-in default, as before), `ask` (the server shows a
//! permission card listing the files and writes only after Allow), or `off` (nothing is
//! written on open). An explicit `hotsheet-cli setup --refresh` always applies.
//!
//! The maintainer chose an app setting with a per-project override: the Global layer holds
//! the value for every project on this machine and the Local layer overrides it for one
//! project on this machine. It is never Shared, because whether to be asked is each
//! person's own consent choice, not project workflow.

use serde_json::Value;

use crate::settings::{Scope, Settings, SettingsError};

/// The registered key.
pub const SETTING: &str = "ai_setup.refresh_on_open";

/// What the project-open refresh does with generated AI-tool files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RefreshOnOpen {
    /// Refresh without asking, as before this setting existed.
    #[default]
    Automatic,
    /// Plan the refresh and ask in a permission card before writing.
    Ask,
    /// Write nothing on open.
    Off,
}

impl RefreshOnOpen {
    /// The wire value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Ask => "ask",
            Self::Off => "off",
        }
    }

    /// Parse a setting value; `None` for anything but the three names.
    #[must_use]
    pub fn parse(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "automatic" => Some(Self::Automatic),
            "ask" => Some(Self::Ask),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// Refuse a value other than the three names, and the Shared scope.
pub(crate) fn validate(value: &Value, scope: Scope) -> Result<(), SettingsError> {
    let spec = crate::settings_registry::require(SETTING)?;
    crate::settings_registry::require_scope(spec, scope)?;
    if RefreshOnOpen::parse(value).is_none() {
        return Err(SettingsError::Invalid {
            key: SETTING.into(),
            source: <serde_json::Error as serde::de::Error>::custom(
                "expected \"automatic\", \"ask\", or \"off\"",
            ),
        });
    }
    Ok(())
}

impl Settings {
    /// The effective mode (Global < Local), automatic when no layer sets it. A value that
    /// is not one of the three names reads as automatic, as it did before the setting.
    pub fn refresh_on_open(&self) -> Result<RefreshOnOpen, SettingsError> {
        Ok(self
            .get_effective(SETTING)?
            .and_then(|value| RefreshOnOpen::parse(&value))
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings() -> (tempfile::TempDir, tempfile::TempDir, Settings) {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let settings = Settings::for_project_with_global_home(root.path(), home.path());
        (root, home, settings)
    }

    #[test]
    fn hs2_k99rb5_defaults_to_automatic_and_round_trips_each_mode() {
        let (_root, _home, settings) = settings();
        assert_eq!(
            settings.refresh_on_open().unwrap(),
            RefreshOnOpen::Automatic
        );
        for mode in [
            RefreshOnOpen::Ask,
            RefreshOnOpen::Off,
            RefreshOnOpen::Automatic,
        ] {
            assert_eq!(RefreshOnOpen::parse(&json!(mode.as_str())), Some(mode));
            settings
                .set(SETTING, json!(mode.as_str()), Scope::Global)
                .unwrap();
            assert_eq!(settings.refresh_on_open().unwrap(), mode);
        }
    }

    #[test]
    fn hs2_k99rb5_the_project_override_wins_and_reset_inherits_the_app_value() {
        let (_root, _home, settings) = settings();
        settings.set(SETTING, json!("ask"), Scope::Global).unwrap();
        settings.set(SETTING, json!("off"), Scope::Local).unwrap();
        assert_eq!(settings.refresh_on_open().unwrap(), RefreshOnOpen::Off);
        // Repeated transitions: Local back to automatic, then removed.
        settings
            .set(SETTING, json!("automatic"), Scope::Local)
            .unwrap();
        assert_eq!(
            settings.refresh_on_open().unwrap(),
            RefreshOnOpen::Automatic
        );
        assert!(settings.unset(SETTING, Scope::Local).unwrap());
        assert_eq!(settings.refresh_on_open().unwrap(), RefreshOnOpen::Ask);
        assert!(settings.unset(SETTING, Scope::Global).unwrap());
        assert_eq!(
            settings.refresh_on_open().unwrap(),
            RefreshOnOpen::Automatic
        );
    }

    #[test]
    fn hs2_k99rb5_refuses_shared_and_unknown_values() {
        let (_root, _home, settings) = settings();
        let shared = settings
            .set(SETTING, json!("ask"), Scope::Shared)
            .unwrap_err();
        assert_eq!(
            shared.code(),
            Some(crate::settings_registry::SCOPE_NOT_ALLOWED)
        );
        for bad in [json!("never"), json!(true), json!(null), json!("ASK")] {
            assert!(
                settings.set(SETTING, bad.clone(), Scope::Local).is_err(),
                "{bad}"
            );
        }
        assert_eq!(
            settings.refresh_on_open().unwrap(),
            RefreshOnOpen::Automatic
        );
    }
}
