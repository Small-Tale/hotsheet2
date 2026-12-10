//! A ticket source configured in one process generation (HS2-5P32MR).

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use hotsheet_plugin_protocol::ticket_source::{self, StreamMethod, UnaryMethod};
use hotsheet_plugin_protocol::{Payload, PluginError, v1};
use serde::{Serialize, de::DeserializeOwned};

use crate::connection::{Connection, Event, StartError};
use crate::host::{CallStream, new_stream, wait_for_reply};
use crate::ticket_source_scope::ScopedTicketSourceRequest;

/// A configured ticket source bound to one plugin process generation.
#[derive(Clone)]
pub struct TicketSourceSession {
    connection: Arc<Connection>,
    connection_id: String,
    default_deadline: Duration,
}

impl TicketSourceSession {
    pub(crate) fn new(
        connection: Arc<Connection>,
        connection_id: String,
        default_deadline: Duration,
    ) -> Self {
        Self {
            connection,
            connection_id,
            default_deadline,
        }
    }

    /// The qualified connection id to put in the request.
    pub fn connection_id(&self) -> &str {
        &self.connection_id
    }

    /// Calls the same process that acknowledged configuration. A closed connection
    /// returns unavailable without replaying the operation on a replacement process.
    pub fn call<Req, Resp>(
        &self,
        method: &UnaryMethod<Req, Resp>,
        request: &Req,
        deadline: Option<Duration>,
    ) -> Result<Resp, PluginError>
    where
        Req: prost::Message + Serialize + ScopedTicketSourceRequest,
        Resp: prost::Message + Default + DeserializeOwned,
    {
        if method.name() == ticket_source::method::CONFIGURE.name() {
            return Err(PluginError::invalid_argument(
                "configure a ticket source through its host",
            ));
        }
        self.check_scope(request)?;
        self.connection.remember_secrets(request.secret_values());
        let deadline = deadline.unwrap_or(self.default_deadline);
        let (call_id, rx) = start_pinned_call(&self.connection, method.name(), request, deadline)?;
        wait_for_reply(
            &self.connection,
            call_id,
            rx,
            method.name(),
            deadline,
            |payload| method.decode_reply(payload),
        )
    }

    /// Starts a stream on the configured process. An interrupted change feed
    /// can be resumed by opening a new session with the last applied cursor.
    pub fn stream<Req, Item>(
        &self,
        method: &StreamMethod<Req, Item>,
        request: &Req,
        deadline: Option<Duration>,
    ) -> Result<CallStream<Item, v1::Empty>, PluginError>
    where
        Req: prost::Message + Serialize + ScopedTicketSourceRequest,
        Item: prost::Message + Default + DeserializeOwned,
    {
        self.check_scope(request)?;
        self.connection.remember_secrets(request.secret_values());
        let (call_id, rx) = start_pinned_call(
            &self.connection,
            method.name(),
            request,
            deadline.unwrap_or_default(),
        )?;
        Ok(new_stream(
            self.connection.clone(),
            call_id,
            rx,
            deadline,
            StreamMethod::<Req, Item>::decode_item,
            StreamMethod::<Req, Item>::decode_reply,
        ))
    }
    fn check_scope(&self, request: &impl ScopedTicketSourceRequest) -> Result<(), PluginError> {
        if request.provider_connection_id() == Some(self.connection_id()) {
            Ok(())
        } else {
            Err(PluginError::invalid_argument(
                "ticket-source request does not match the configured connection",
            ))
        }
    }
}

pub(crate) fn start_pinned_call<Req: prost::Message + Serialize>(
    connection: &Connection,
    method: &str,
    request: &Req,
    deadline: Duration,
) -> Result<(u64, Receiver<Event>), PluginError> {
    let payload = Payload::encode(connection.transport, request);
    connection
        .start_call(method, payload, deadline.as_millis() as u64)
        .map_err(|error| match error {
            StartError::Closing => {
                PluginError::unavailable("the configured plugin process is closing")
            }
            StartError::Failed(error) => error,
        })
}
