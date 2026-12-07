//! Shared worker transport failures (HS2-F6JFZ3).

use hotsheet_ticketing::{
    StoreError, checkouts::CheckoutError, provisional::SpeculationPolicyError,
    settings::SettingsError,
};
use std::io;

use super::strategy::StrategyPolicyError;

#[derive(Debug, thiserror::Error)]
pub enum CoordinationError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    UnsupportedVersion(String),
    #[error("{0}")]
    Corrupt(String),
    #[error("{0}")]
    UnsupportedSource(String),
    #[error("{0}")]
    Storage(String),
}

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

impl From<io::Error> for CoordinationError {
    fn from(error: io::Error) -> Self {
        Self::io(&error, error.to_string())
    }
}

impl From<serde_json::Error> for CoordinationError {
    fn from(error: serde_json::Error) -> Self {
        Self::json(&error, error.to_string())
    }
}

impl From<SpeculationPolicyError> for CoordinationError {
    fn from(error: SpeculationPolicyError) -> Self {
        Self::Conflict(error.to_string())
    }
}

impl From<CheckoutError> for CoordinationError {
    fn from(error: CheckoutError) -> Self {
        Self::Conflict(error.to_string())
    }
}

impl From<StrategyPolicyError> for CoordinationError {
    fn from(error: StrategyPolicyError) -> Self {
        let message = error.to_string();
        match error {
            StrategyPolicyError::Settings(error) => Self::settings(&error, message),
            StrategyPolicyError::Io(error) => Self::io(&error, message),
            StrategyPolicyError::Serialization(error) => Self::json(&error, message),
            StrategyPolicyError::Invalid(_)
            | StrategyPolicyError::Conflict(_)
            | StrategyPolicyError::Unsupported(_)
            | StrategyPolicyError::Stale(_)
            | StrategyPolicyError::InvalidSetting { .. } => Self::Conflict(message),
        }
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
                CoordinationError::Conflict("plan revision conflict".into()),
                "conflict",
                409,
            ),
            (
                CoordinationError::UnsupportedVersion("incompatible coordination state".into()),
                "unsupported_version",
                426,
            ),
            (
                serde_json::from_slice::<serde_json::Value>(b"{")
                    .unwrap_err()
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
                io::Error::new(io::ErrorKind::PermissionDenied, "synthetic storage denial").into(),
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
            let mapped = CoordinationError::from(error);
            assert_eq!(mapped.to_string(), diagnostic);
            assert_eq!(mapped.code(), code);
            assert_eq!(mapped.status(), status);
        }
    }
}
