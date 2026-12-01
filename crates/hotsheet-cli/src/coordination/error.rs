//! Shared worker transport failures (HS2-F6JFZ3).

use hotsheet_ticketing::{StoreError, settings::SettingsError};
use std::{fmt, io};

use super::strategy::StrategyPolicyError;

#[derive(Debug)]
pub enum CoordinationError {
    Invalid(String),
    NotFound(String),
    Conflict(String),
    UnsupportedVersion(String),
    Corrupt(String),
    UnsupportedSource(String),
    Storage(String),
}

impl fmt::Display for CoordinationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::Invalid(message)
            | Self::NotFound(message)
            | Self::Conflict(message)
            | Self::UnsupportedVersion(message)
            | Self::Corrupt(message)
            | Self::UnsupportedSource(message)
            | Self::Storage(message) => message,
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for CoordinationError {}

impl CoordinationError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "invalid",
            Self::NotFound(_) => "not_found",
            Self::Conflict(_) => "conflict",
            Self::UnsupportedVersion(_) => "unsupported_version",
            Self::Corrupt(_) => "corrupt",
            Self::UnsupportedSource(_) => "unsupported_source",
            Self::Storage(_) => "storage",
        }
    }

    /// One mapping for REST and serverless MCP without an HTTP crate dependency.
    pub fn status(&self) -> u16 {
        match self {
            Self::Invalid(_) => 400,
            Self::NotFound(_) => 404,
            Self::Conflict(_) => 409,
            Self::UnsupportedVersion(_) => 426,
            Self::Corrupt(_) => 500,
            Self::UnsupportedSource(_) => 501,
            Self::Storage(_) => 503,
        }
    }

    fn store(error: &StoreError, message: String) -> Self {
        match error {
            StoreError::NotAStore(_) => Self::NotFound(message),
            error if error.is_io_kind(io::ErrorKind::NotFound) => Self::NotFound(message),
            StoreError::Io(_) | StoreError::IoAt { .. } | StoreError::Git(_) => {
                Self::Storage(message)
            }
            StoreError::Metadata(_)
            | StoreError::Parse { .. }
            | StoreError::InvalidStoreIdentity(_) => Self::Corrupt(message),
            StoreError::UpgradeRequired { .. } | StoreError::UnsupportedStoreSchema { .. } => {
                Self::UnsupportedVersion(message)
            }
            _ => Self::Conflict(message),
        }
    }

    fn settings(error: &SettingsError, message: String) -> Self {
        match error {
            SettingsError::Io(_) => Self::Storage(message),
            SettingsError::Parse { .. } | SettingsError::Invalid { .. } => Self::Corrupt(message),
            SettingsError::UpgradeRequired { .. } => Self::UnsupportedVersion(message),
            SettingsError::Refused { .. } => Self::Conflict(message),
        }
    }

    fn io(error: &io::Error, message: String) -> Self {
        if error.kind() == io::ErrorKind::NotFound {
            Self::NotFound(message)
        } else {
            Self::Storage(message)
        }
    }

    fn json(error: &serde_json::Error, message: String) -> Self {
        if error.is_io() {
            Self::Storage(message)
        } else {
            Self::Corrupt(message)
        }
    }
}

impl From<StoreError> for CoordinationError {
    fn from(error: StoreError) -> Self {
        Self::store(&error, error.to_string())
    }
}

impl From<anyhow::Error> for CoordinationError {
    fn from(error: anyhow::Error) -> Self {
        let error = match error.downcast::<Self>() {
            Ok(classified) => return classified,
            Err(error) => error,
        };
        let message = error.to_string();
        if let Some(error) = error.downcast_ref::<StoreError>() {
            return Self::store(error, message);
        }
        // HS2-KT24W3: the Worker snapshot still crosses this adapter. Its older
        // strategy policy refusals surfaced as conflicts, while source errors
        // retained their store-specific transport classifications.
        if let Some(error) = error.downcast_ref::<StrategyPolicyError>() {
            return match error {
                StrategyPolicyError::Settings(error) => Self::settings(error, message),
                StrategyPolicyError::Io(error) => Self::io(error, message),
                StrategyPolicyError::Serialization(error) => Self::json(error, message),
                StrategyPolicyError::Invalid(_)
                | StrategyPolicyError::Conflict(_)
                | StrategyPolicyError::Unsupported(_)
                | StrategyPolicyError::InvalidSetting { .. } => Self::Conflict(message),
            };
        }
        if let Some(error) = error.downcast_ref::<SettingsError>() {
            return Self::settings(error, message);
        }
        if let Some(error) = error.downcast_ref::<io::Error>() {
            return Self::io(error, message);
        }
        if let Some(error) = error.downcast_ref::<serde_json::Error>() {
            return Self::json(error, message);
        }
        // HS2-R745NB: private coordination still contains untyped policy refusals.
        // Preserve their current conflict response until each producer is migrated.
        Self::Conflict(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_f6jfz3_codes_and_statuses_preserve_the_original_diagnostic() {
        let cases = [
            (
                CoordinationError::Invalid("base must be a full shipping SHA".into()),
                "invalid",
                400,
            ),
            (
                CoordinationError::NotFound("source is not linked to this checkout".into()),
                "not_found",
                404,
            ),
            (
                anyhow::anyhow!("plan revision conflict").into(),
                "conflict",
                409,
            ),
            (
                CoordinationError::UnsupportedVersion("incompatible coordination state".into()),
                "unsupported_version",
                426,
            ),
            (
                anyhow::Error::from(serde_json::from_slice::<serde_json::Value>(b"{").unwrap_err())
                    .into(),
                "corrupt",
                500,
            ),
            (
                CoordinationError::UnsupportedSource(
                    "worker planning is unavailable for this source".into(),
                ),
                "unsupported_source",
                501,
            ),
            (
                anyhow::Error::from(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "synthetic storage denial",
                ))
                .into(),
                "storage",
                503,
            ),
        ];
        for (error, code, status) in cases {
            assert_eq!(error.code(), code);
            assert_eq!(error.status(), status);
            assert!(!error.to_string().starts_with(&format!("{code}:")));
        }
    }

    #[test]
    fn hs2_kt24w3_worker_strategy_failures_keep_the_existing_status_and_text() {
        let cases = [
            (
                StrategyPolicyError::Invalid("unknown development strategy synthetic".into()),
                "conflict",
                409,
            ),
            (
                StrategyPolicyError::Unsupported("unsupported strategy version".into()),
                "conflict",
                409,
            ),
            (
                StrategyPolicyError::InvalidSetting {
                    key: "development_strategy",
                    error: serde_json::from_slice::<serde_json::Value>(b"{").unwrap_err(),
                },
                "conflict",
                409,
            ),
            (
                StrategyPolicyError::Settings(SettingsError::UpgradeRequired {
                    scope: "shared",
                    found: "999".into(),
                    supported: 2,
                }),
                "unsupported_version",
                426,
            ),
            (
                StrategyPolicyError::Io(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "synthetic launch denial",
                )),
                "storage",
                503,
            ),
        ];
        for (error, code, status) in cases {
            let diagnostic = error.to_string();
            let mapped = CoordinationError::from(anyhow::Error::from(error));
            assert_eq!(mapped.to_string(), diagnostic);
            assert_eq!(mapped.code(), code);
            assert_eq!(mapped.status(), status);
        }
    }
}
