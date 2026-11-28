//! Ticket-source method names and handling of credential-bearing configuration.
use std::fmt;

use crate::{Payload, PluginError, v1};

/// Capability name in the plugin manifest and handshake.
pub const CAPABILITY: &str = "ticket_source";

/// Methods defined by `ticket_source.proto`.
pub mod method {
    pub const CONFIGURE: &str = "ticket_source.Configure";
    pub const DESCRIBE: &str = "ticket_source.Describe";
    pub const PARSE_NATIVE_ID: &str = "ticket_source.ParseNativeId";
    pub const WATCH: &str = "ticket_source.Watch";
    pub const GET_ATTACHMENT: &str = "ticket_source.GetAttachment";
}

/// Decodes configuration without exposing reflected input from a decoder error.
pub fn decode_configure(
    payload: &Payload,
) -> Result<v1::TicketSourceConfigureRequest, PluginError> {
    payload
        .decode()
        .map_err(|_| PluginError::invalid_argument("malformed ticket-source configuration"))
}

impl fmt::Debug for v1::TicketSourceConfigureRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TicketSourceConfigureRequest")
            .finish_non_exhaustive()
    }
}
