//! The `ai_drive` capability (docs/38 §38.9, HS2-8Q4K4S): method names and the
//! credential-safe handling of a turn's launch request.

use std::fmt;

use serde::de::DeserializeOwned;

use crate::{Payload, PluginError, v1};

/// Capability name in the plugin manifest and handshake.
pub const CAPABILITY: &str = "ai_drive";

pub use crate::v1::ai_drive_methods as method;

/// Decodes an `ai_drive` payload. The error never repeats payload contents, which can
/// carry the launched tool's environment.
pub fn decode<T>(payload: &Payload) -> Result<T, PluginError>
where
    T: prost::Message + Default + DeserializeOwned,
{
    payload
        .decode()
        .map_err(|_| PluginError::invalid_argument("malformed ai-drive payload"))
}

impl fmt::Debug for v1::AiDriveRunRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AiDriveRunRequest")
            .field("drive", &self.drive)
            .field("connection_id", &self.connection_id)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for v1::AiDriveEnv {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AiDriveEnv")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for v1::AiDriveStatusLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AiDriveStatusLine")
            .field("input_len", &self.input.len())
            .field("observed_at_ms", &self.observed_at_ms)
            .finish()
    }
}
