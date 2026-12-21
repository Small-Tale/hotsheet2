//! The settings key registry (HS2-Y3D3SW, part of HS2-BDW1BN): which [`Scope`]s each
//! user-facing key may be written to, and where a write goes by default.
//!
//! The effective-first settings UI shows one scope chip per setting and offers only the
//! scopes listed here. A key absent from the registry is not readable or writable through
//! the generic settings routes. Its feature route, the CLI, and other callers of
//! [`crate::Settings`] are unaffected. The default scope of every entry is the scope its
//! feature route already writes, so adopting the registry changes no behavior.
//!
//! Admitting a key is deliberate: its feature route's side effects after a write (for
//! example the time-zone announcement) must be reproduced by the server's generic write
//! before the key is listed (`docs/04-core-server-cli.md` §4.7.1).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::settings::{Scope, Settings, SettingsError};

/// One registered key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingSpec {
    pub key: &'static str,
    /// The scopes a write may target, widest first.
    pub scopes: &'static [Scope],
    /// Where a write goes when the caller names no scope: today's feature-route scope.
    pub default_scope: Scope,
}

const ALL: &[Scope] = &[Scope::Global, Scope::Shared, Scope::Local];
const SHARED_ONLY: &[Scope] = &[Scope::Shared];
/// A personal machine setting: this project on this machine, or every project on it.
const MACHINE: &[Scope] = &[Scope::Global, Scope::Local];
const LOCAL_ONLY: &[Scope] = &[Scope::Local];

/// The registered keys. Keep the time-zone rule in step with
/// [`crate::project_time_zone::validate_time_zone_write`]; a test pins the agreement.
pub const REGISTRY: &[SettingSpec] = &[
    // Project › General (HS2-FN018Q): project workflow, so Shared by default, but a person may
    // keep their own value on this machine or for every project on it.
    SettingSpec {
        key: crate::settings::AUTO_GROUP_NEW_TICKETS_SETTING,
        scopes: ALL,
        default_scope: Scope::Shared,
    },
    // Project › Lifecycle (HS2-KPD942).
    SettingSpec {
        key: crate::settings::TRASH_CLEANUP_DAYS_SETTING,
        scopes: ALL,
        default_scope: Scope::Shared,
    },
    // Project › General (HS2-SZF152): every clone must agree on deadlines.
    SettingSpec {
        key: crate::project_time_zone::TIME_ZONE_SETTING,
        scopes: SHARED_ONLY,
        default_scope: Scope::Shared,
    },
    // Project › Ticket guidance (HS2-6HNKGA): per-category and per-tag AI guidance. Entries layer
    // one by one, so each scope holds its own array; project workflow, Shared by default.
    SettingSpec {
        key: crate::auto_context::SETTING_KEY,
        scopes: ALL,
        default_scope: Scope::Shared,
    },
    // Project activity digest (HS2-0JTWR2): one schedule per project, shared by its clones.
    SettingSpec {
        key: crate::digest_schedule::DIGEST_SCHEDULE_SETTING,
        scopes: SHARED_ONLY,
        default_scope: Scope::Shared,
    },
    SettingSpec {
        key: crate::milestone_rollup::THRESHOLDS_SETTING,
        scopes: SHARED_ONLY,
        default_scope: Scope::Shared,
    },
    // HS2-JXQJKR: the assignment authority and all readers share the fairness delay.
    SettingSpec {
        key: crate::settings::STARVATION_DELAY_SETTING,
        scopes: SHARED_ONLY,
        default_scope: Scope::Shared,
    },
    SettingSpec {
        key: crate::settings::FOCUSED_MILESTONES_SETTING,
        scopes: SHARED_ONLY,
        default_scope: Scope::Shared,
    },
    // Project › Terminals (HS2-BDW1BN): shell history is personal, never committed for the team.
    SettingSpec {
        key: crate::settings::INHERIT_GLOBAL_SHELL_HISTORY_SETTING,
        scopes: MACHINE,
        default_scope: Scope::Local,
    },
    // Project › Permissions (HS2-BDW1BN): automatic decisions stay project-local, as
    // `Settings::set` already enforces; the chip shows where it lives and offers Reset.
    SettingSpec {
        key: crate::permission_automation::SETTING,
        scopes: LOCAL_ONLY,
        default_scope: Scope::Local,
    },
    // Project › Project guidance (HS2-K99RB5): an app setting (every project on this machine)
    // with a per-project override on this machine; never committed, as it is consent to write.
    SettingSpec {
        key: crate::setup_refresh::SETTING,
        scopes: MACHINE,
        default_scope: Scope::Global,
    },
];

/// The registered spec for `key`, if any.
pub fn spec(key: &str) -> Option<&'static SettingSpec> {
    REGISTRY.iter().find(|spec| spec.key == key)
}

/// Stable refusal codes of the generic settings routes.
pub const UNKNOWN_SETTING: &str = "unknown_setting";
pub const SCOPE_NOT_ALLOWED: &str = "scope_not_allowed";

impl Scope {
    /// The wire name: `global`, `shared`, or `local`.
    pub fn as_str(self) -> &'static str {
        self.label()
    }

    /// Parse a wire name.
    pub fn parse(name: &str) -> Option<Scope> {
        match name {
            "global" => Some(Scope::Global),
            "shared" => Some(Scope::Shared),
            "local" => Some(Scope::Local),
            _ => None,
        }
    }
}

impl Serialize for Scope {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Scope::parse(&name).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown settings scope {name:?}; expected global, shared, or local"
            ))
        })
    }
}

/// The registered spec for `key`, or a refusal naming the key.
pub fn require(key: &str) -> Result<&'static SettingSpec, SettingsError> {
    spec(key).ok_or_else(|| SettingsError::Refused {
        code: UNKNOWN_SETTING,
        message: format!("{key} is not a setting the settings view can read or change."),
    })
}

/// Refuse a scope the key does not allow.
pub fn require_scope(spec: &SettingSpec, scope: Scope) -> Result<(), SettingsError> {
    if spec.scopes.contains(&scope) {
        return Ok(());
    }
    let allowed = spec
        .scopes
        .iter()
        .map(|scope| scope.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Err(SettingsError::Refused {
        code: SCOPE_NOT_ALLOWED,
        message: format!(
            "{} can only be stored in the {allowed} settings, not {}.",
            spec.key,
            scope.as_str()
        ),
    })
}

/// Each layer's own value for one key.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SettingLayers {
    pub global: Option<Value>,
    pub shared: Option<Value>,
    pub local: Option<Value>,
}

/// Where a registered key's effective value comes from (HS2-Y3D3SW).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingProvenance {
    pub key: &'static str,
    pub scopes: &'static [Scope],
    pub default_scope: Scope,
    /// The effective value, absent when no layer sets it and the built-in default applies.
    pub effective: Option<Value>,
    /// The most specific layer that sets the key; absent means the built-in default.
    pub source: Option<Scope>,
    pub layers: SettingLayers,
    /// The value that applies when no layer sets the key: data the settings view shows
    /// (HS2-6HNKGA: the built-in `auto_context` guidance) or the plain default a scope move
    /// writes when nothing is set yet (HS2-BDW1BN); absent for keys without a fixed default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_in: Option<Value>,
}

/// The built-in value that applies when no layer sets `key`, if it has one (HS2-6HNKGA,
/// HS2-BDW1BN). A scope move from the built-in default writes this value, so it must pass the
/// key's own write validation; a test pins that for every entry.
fn built_in(key: &str) -> Option<Value> {
    match key {
        crate::auto_context::SETTING_KEY => {
            serde_json::to_value(crate::auto_context::defaults()).ok()
        }
        crate::settings::AUTO_GROUP_NEW_TICKETS_SETTING => {
            Some(Value::Bool(crate::settings::DEFAULT_AUTO_GROUP_NEW_TICKETS))
        }
        crate::settings::TRASH_CLEANUP_DAYS_SETTING => {
            Some(Value::from(crate::settings::DEFAULT_TRASH_CLEANUP_DAYS))
        }
        crate::settings::INHERIT_GLOBAL_SHELL_HISTORY_SETTING => Some(Value::Bool(
            crate::settings::DEFAULT_INHERIT_GLOBAL_SHELL_HISTORY,
        )),
        crate::permission_automation::SETTING => {
            serde_json::to_value(crate::permission_automation::PermissionAutomation::default()).ok()
        }
        crate::settings::STARVATION_DELAY_SETTING => Some(Value::from(
            crate::settings::DEFAULT_STARVATION_DELAY_SECONDS,
        )),
        crate::settings::FOCUSED_MILESTONES_SETTING => Some(Value::Array(Vec::new())),
        crate::setup_refresh::SETTING => Some(Value::from(
            crate::setup_refresh::RefreshOnOpen::default().as_str(),
        )),
        _ => None,
    }
}

/// The provenance of `spec`'s key from the three layer maps (Global < Shared < Local).
pub fn provenance_from_maps(
    spec: &'static SettingSpec,
    global: &Map<String, Value>,
    shared: &Map<String, Value>,
    local: &Map<String, Value>,
) -> SettingProvenance {
    let layers = SettingLayers {
        global: global.get(spec.key).cloned(),
        shared: shared.get(spec.key).cloned(),
        local: local.get(spec.key).cloned(),
    };
    let (source, effective) = if let Some(value) = &layers.local {
        (Some(Scope::Local), Some(value.clone()))
    } else if let Some(value) = &layers.shared {
        (Some(Scope::Shared), Some(value.clone()))
    } else if let Some(value) = &layers.global {
        (Some(Scope::Global), Some(value.clone()))
    } else {
        (None, None)
    };
    SettingProvenance {
        key: spec.key,
        scopes: spec.scopes,
        default_scope: spec.default_scope,
        effective,
        source,
        layers,
        built_in: built_in(spec.key),
    }
}

impl Settings {
    /// The provenance of each requested registered key, reading each layer once.
    pub fn provenance(
        &self,
        specs: &[&'static SettingSpec],
    ) -> Result<Vec<SettingProvenance>, SettingsError> {
        let global = self.map(Scope::Global)?;
        let shared = self.map(Scope::Shared)?;
        let local = self.map(Scope::Local)?;
        Ok(specs
            .iter()
            .map(|spec| provenance_from_maps(spec, &global, &shared, &local))
            .collect())
    }

    /// Write a registered key to one allowed scope through the ordinary validated writer.
    pub fn set_registered(
        &self,
        key: &str,
        value: Value,
        scope: Scope,
    ) -> Result<(), SettingsError> {
        let spec = require(key)?;
        require_scope(spec, scope)?;
        self.set(key, value, scope)
    }

    /// Remove a registered key from one allowed scope; returns whether it was present.
    pub fn unset_registered(&self, key: &str, scope: Scope) -> Result<bool, SettingsError> {
        let spec = require(key)?;
        require_scope(spec, scope)?;
        self.unset(key, scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(entries: &[(&str, Value)]) -> Map<String, Value> {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect()
    }

    #[test]
    fn hs2_y3d3sw_every_entry_is_unique_and_defaults_to_an_allowed_scope() {
        let mut seen = std::collections::HashSet::new();
        for spec in REGISTRY {
            assert!(seen.insert(spec.key), "{} registered twice", spec.key);
            assert!(!spec.scopes.is_empty(), "{} allows no scope", spec.key);
            assert!(spec.scopes.contains(&spec.default_scope), "{}", spec.key);
        }
    }

    #[test]
    fn hs2_y3d3sw_the_time_zone_entry_agrees_with_its_write_rule() {
        let spec = spec(crate::project_time_zone::TIME_ZONE_SETTING).unwrap();
        for scope in ALL {
            let allowed_by_rule =
                crate::project_time_zone::validate_time_zone_write(&json!("UTC"), *scope).is_ok();
            assert_eq!(spec.scopes.contains(scope), allowed_by_rule, "{scope:?}");
        }
    }

    #[test]
    fn hs2_y3d3sw_the_most_specific_layer_supplies_the_value() {
        let spec = spec("trash_cleanup_days").unwrap();
        let none = Map::new();
        let provenance = provenance_from_maps(spec, &none, &none, &none);
        assert_eq!((provenance.source, provenance.effective), (None, None));
        let global = map(&[("trash_cleanup_days", json!(7))]);
        let shared = map(&[("trash_cleanup_days", json!(14))]);
        let local = map(&[("trash_cleanup_days", json!(3))]);
        let cases = [
            (&global, &none, &none, Some(Scope::Global), Some(json!(7))),
            (
                &global,
                &shared,
                &none,
                Some(Scope::Shared),
                Some(json!(14)),
            ),
            (&none, &shared, &local, Some(Scope::Local), Some(json!(3))),
            (&global, &none, &local, Some(Scope::Local), Some(json!(3))),
        ];
        for (g, s, l, source, effective) in cases {
            let provenance = provenance_from_maps(spec, g, s, l);
            assert_eq!(provenance.source, source);
            assert_eq!(provenance.effective, effective);
            assert_eq!(
                provenance.layers.global,
                g.get("trash_cleanup_days").cloned()
            );
            assert_eq!(
                provenance.layers.local,
                l.get("trash_cleanup_days").cloned()
            );
        }
    }

    #[test]
    fn hs2_6hnkga_auto_context_reports_its_built_in_guidance_and_others_report_none() {
        let none = Map::new();
        let guidance = provenance_from_maps(spec("auto_context").unwrap(), &none, &none, &none);
        assert_eq!(
            guidance.built_in,
            Some(serde_json::to_value(crate::auto_context::defaults()).unwrap())
        );
        assert_eq!(guidance.default_scope, Scope::Shared);
        assert_eq!(guidance.scopes, ALL);
        let zone = provenance_from_maps(spec("time_zone").unwrap(), &none, &none, &none);
        assert_eq!(zone.built_in, None);
        assert!(
            serde_json::to_value(&zone)
                .unwrap()
                .get("built_in")
                .is_none()
        );
    }

    #[test]
    fn hs2_bdw1bn_every_built_in_value_passes_its_own_write_validation() {
        // A scope move from the built-in default writes `built_in`, so it must be writable at
        // every scope the key allows.
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let settings = Settings::for_project_with_global_home(root.path(), home.path());
        for spec in REGISTRY {
            let Some(value) = built_in(spec.key) else {
                continue;
            };
            for scope in spec.scopes {
                settings
                    .set_registered(spec.key, value.clone(), *scope)
                    .unwrap_or_else(|error| panic!("{} at {scope:?}: {error}", spec.key));
            }
        }
        let none = Map::new();
        let terminal = provenance_from_maps(
            spec(crate::settings::INHERIT_GLOBAL_SHELL_HISTORY_SETTING).unwrap(),
            &none,
            &none,
            &none,
        );
        assert_eq!(terminal.built_in, Some(json!(false)));
        assert_eq!(terminal.scopes, MACHINE);
        assert_eq!(terminal.default_scope, Scope::Local);
    }

    #[test]
    fn hs2_k99rb5_refresh_on_open_is_an_app_setting_with_a_project_override() {
        let none = Map::new();
        let spec = spec(crate::setup_refresh::SETTING).unwrap();
        assert_eq!(spec.scopes, MACHINE);
        assert_eq!(spec.default_scope, Scope::Global);
        let builtin = provenance_from_maps(spec, &none, &none, &none);
        assert_eq!(builtin.built_in, Some(json!("automatic")));
        assert_eq!(builtin.source, None);
        let global = map(&[(crate::setup_refresh::SETTING, json!("ask"))]);
        let local = map(&[(crate::setup_refresh::SETTING, json!("off"))]);
        let app = provenance_from_maps(spec, &global, &none, &none);
        assert_eq!(
            (app.source, app.effective),
            (Some(Scope::Global), Some(json!("ask")))
        );
        let project = provenance_from_maps(spec, &global, &none, &local);
        assert_eq!(
            (project.source, project.effective),
            (Some(Scope::Local), Some(json!("off")))
        );
    }

    #[test]
    fn hs2_bdw1bn_terminal_and_permission_keys_refuse_shared_and_bad_values() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let settings = Settings::for_project_with_global_home(root.path(), home.path());
        let key = crate::settings::INHERIT_GLOBAL_SHELL_HISTORY_SETTING;
        let shared = settings
            .set_registered(key, json!(true), Scope::Shared)
            .unwrap_err();
        assert_eq!(shared.code(), Some(SCOPE_NOT_ALLOWED));
        assert!(
            settings
                .set_registered(key, json!("yes"), Scope::Local)
                .is_err()
        );
        settings
            .set_registered(key, json!(true), Scope::Global)
            .unwrap();
        assert!(settings.inherit_global_shell_history().unwrap());
        settings
            .set_registered(key, json!(false), Scope::Local)
            .unwrap();
        assert!(!settings.inherit_global_shell_history().unwrap());
        assert!(settings.unset_registered(key, Scope::Local).unwrap());
        assert!(settings.inherit_global_shell_history().unwrap());

        let automation = crate::permission_automation::SETTING;
        for scope in [Scope::Global, Scope::Shared] {
            let refused = settings
                .set_registered(
                    automation,
                    json!({"action": "off", "delayMs": 60000}),
                    scope,
                )
                .unwrap_err();
            assert_eq!(refused.code(), Some(SCOPE_NOT_ALLOWED), "{scope:?}");
        }
        assert!(
            settings
                .set_registered(
                    automation,
                    json!({"action": "allow", "delayMs": 7}),
                    Scope::Local
                )
                .is_err()
        );
    }

    #[test]
    fn hs2_y3d3sw_scope_names_round_trip_and_refuse_unknown_names() {
        for scope in ALL {
            assert_eq!(Scope::parse(scope.as_str()), Some(*scope));
            let wire = serde_json::to_value(scope).unwrap();
            assert_eq!(serde_json::from_value::<Scope>(wire).unwrap(), *scope);
        }
        assert!(serde_json::from_value::<Scope>(json!("browser")).is_err());
    }

    #[test]
    fn hs2_y3d3sw_writes_refuse_unknown_keys_and_disallowed_scopes() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let settings = Settings::for_project_with_global_home(root.path(), home.path());
        let unknown = settings
            .set_registered("ai.defaults", json!({}), Scope::Local)
            .unwrap_err();
        assert_eq!(unknown.code(), Some(UNKNOWN_SETTING));
        let refused = settings
            .set_registered("time_zone", json!("UTC"), Scope::Local)
            .unwrap_err();
        assert_eq!(refused.code(), Some(SCOPE_NOT_ALLOWED));
        assert!(settings.get("time_zone", Scope::Local).unwrap().is_none());
        assert_eq!(
            settings
                .unset_registered("time_zone", Scope::Global)
                .unwrap_err()
                .code(),
            Some(SCOPE_NOT_ALLOWED)
        );
        // The ordinary validation still runs at an allowed scope.
        assert!(
            settings
                .set_registered("trash_cleanup_days", json!(0), Scope::Local)
                .is_err()
        );
    }

    #[test]
    fn hs2_y3d3sw_override_reset_and_refill_move_the_source() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let settings = Settings::for_project_with_global_home(root.path(), home.path());
        let spec = spec("auto_group_new_tickets").unwrap();
        let read = |settings: &Settings| settings.provenance(&[spec]).unwrap().remove(0);
        assert_eq!(read(&settings).source, None);
        settings
            .set_registered(spec.key, json!(false), Scope::Shared)
            .unwrap();
        assert_eq!(read(&settings).source, Some(Scope::Shared));
        settings
            .set_registered(spec.key, json!(true), Scope::Local)
            .unwrap();
        let overridden = read(&settings);
        assert_eq!(
            (overridden.source, overridden.effective),
            (Some(Scope::Local), Some(json!(true)))
        );
        assert_eq!(overridden.layers.shared, Some(json!(false)));
        assert!(settings.unset_registered(spec.key, Scope::Local).unwrap());
        assert!(!settings.unset_registered(spec.key, Scope::Local).unwrap());
        assert_eq!(read(&settings).effective, Some(json!(false)));
        settings
            .set_registered(spec.key, json!(true), Scope::Global)
            .unwrap();
        assert_eq!(read(&settings).source, Some(Scope::Shared));
        assert!(settings.unset_registered(spec.key, Scope::Shared).unwrap());
        let global = read(&settings);
        assert_eq!(
            (global.source, global.effective),
            (Some(Scope::Global), Some(json!(true)))
        );
        settings
            .set_registered(spec.key, json!(false), Scope::Local)
            .unwrap();
        assert_eq!(read(&settings).source, Some(Scope::Local));
    }
}
