//! HS2-VSCVZQ: a single machine-wide Feature Areas tool over the existing settings contract.

use super::{Backend, BackendError, be_msg};
use hotsheet_ticketing::{Scope, Settings, features};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

pub(crate) const NAME: &str = "hotsheet_feature_settings";
pub(crate) const PATH: &str = "/feature-settings";

pub(crate) fn definition() -> Value {
    json!({
        "name": NAME,
        "description": "Read machine-wide Feature Areas defaults, configured choices and effective values, or set one feature for this host. Default clears the explicit choice. Changes affect every client of this host.",
        "inputSchema": {
            "type": "object",
            "required": ["action"],
            "additionalProperties": false,
            "properties": {
                "action": { "type": "string", "enum": ["get", "set"] },
                "feature": { "type": "string", "description": "Registered feature ID, required for set" },
                "choice": { "type": "string", "enum": ["on", "off", "default"], "description": "Required for set" }
            }
        }
    })
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Get {},
    Set { feature: String, choice: Choice },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Choice {
    On,
    Off,
    Default,
}

pub(crate) fn dispatch(args: &Value, backend: &dyn Backend) -> Result<Value, String> {
    match Request::deserialize(args).map_err(|error| error.to_string())? {
        Request::Get {} => backend.get(PATH, &[]).map_err(be_msg),
        Request::Set { feature, choice } => {
            if features::definition(&feature).is_none() {
                return Err(features::FeatureSettingError::Unknown(feature).to_string());
            }
            let value = match choice {
                Choice::On => Some(true),
                Choice::Off => Some(false),
                Choice::Default => None,
            };
            backend
                .send("PUT", PATH, &json!({ (feature): value }))
                .map_err(be_msg)
        }
    }
}

fn settings_error(error: impl std::fmt::Display) -> BackendError {
    BackendError {
        status: Some(400),
        message: error.to_string(),
    }
}

pub(crate) fn read(settings: &Settings) -> Result<Value, BackendError> {
    let stored = settings.map(Scope::Global).map_err(settings_error)?;
    serde_json::to_value(features::view(|key| stored.get(key).cloned())).map_err(settings_error)
}

pub(crate) fn write(settings: &Settings, home: &Path, body: &Value) -> Result<Value, BackendError> {
    let choices = features::ConfiguredFeatures::deserialize(body).map_err(settings_error)?;
    features::validate_configured(&choices).map_err(settings_error)?;
    if choices.len() != 1 {
        return Err(settings_error("set exactly one Feature Areas choice"));
    }
    for (id, value) in choices {
        let key = features::setting_key(&id);
        match value {
            Some(on) => settings
                .set(&key, json!(on), Scope::Global)
                .map_err(settings_error)?,
            None => {
                settings
                    .unset(&key, Scope::Global)
                    .map_err(settings_error)?;
            }
        }
    }
    let mut result = read(settings)?;
    if hotsheet_launch::external_launch::notify_running_servers(home, "feature-settings/changed")
        .is_err()
    {
        result["warnings"] =
            json!(["Saved the feature choice, but could not notify every running client."]);
    }
    Ok(result)
}
