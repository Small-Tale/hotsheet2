//! Typed dispatch for Hot Sheet ticket-source plugins (HS2-0M14YS).
//!
//! Register handlers with the generated method descriptors and run them on the
//! protocol crate's stdio loop. The same implementation serves JSON-RPC and
//! framed protobuf. Methods without a handler return `unsupported`.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hotsheet_plugin_protocol::Payload;
use hotsheet_plugin_protocol::handshake::HandshakeError;
use hotsheet_plugin_protocol::serve::{Handler, ServeOptions, serve};
use hotsheet_plugin_protocol::ticket_source::{CAPABILITY, StreamMethod, UnaryMethod};
use serde::{Serialize, de::DeserializeOwned};

pub use hotsheet_plugin_protocol::serve::CallContext;
pub use hotsheet_plugin_protocol::ticket_source::{
    VERIFICATION_CONNECTION_ID, VERIFICATION_LOCATOR, method,
};
pub use hotsheet_plugin_protocol::{PluginError, Transport, code, v1};

type Route<S> = dyn Fn(&S, &Payload, &CallContext) -> Result<Payload, PluginError> + Send + Sync;

/// Dispatches generated unary and streaming methods to a shared provider.
///
/// The provider owns connection configuration and scope validation. Its
/// handlers can run concurrently on separate protocol call threads.
pub struct TicketSource<S> {
    source: S,
    routes: HashMap<&'static str, Box<Route<S>>>,
}

impl<S: Send + Sync + 'static> TicketSource<S> {
    pub fn new(source: S) -> Self {
        Self {
            source,
            routes: HashMap::new(),
        }
    }

    /// Registers or replaces the handler for one generated unary method.
    pub fn unary<Request, Reply>(
        mut self,
        method: &'static UnaryMethod<Request, Reply>,
        handle: impl Fn(&S, Request, &CallContext) -> Result<Reply, PluginError> + Send + Sync + 'static,
    ) -> Self
    where
        Request: prost::Message + Default + DeserializeOwned + 'static,
        Reply: prost::Message + Serialize + 'static,
    {
        self.routes.insert(
            method.name(),
            Box::new(move |source, payload, context| {
                let request = method.decode_request(payload)?;
                let reply = handle(source, request, context)?;
                Ok(context.reply(&reply))
            }),
        );
        self
    }

    /// Registers or replaces the handler for a generated streaming method.
    pub fn stream<Request, Item>(
        mut self,
        method: &'static StreamMethod<Request, Item>,
        handle: impl Fn(&S, Request, Stream<'_, Item>) -> Result<(), PluginError>
        + Send
        + Sync
        + 'static,
    ) -> Self
    where
        Request: prost::Message + Default + DeserializeOwned + 'static,
        Item: prost::Message + Serialize + 'static,
    {
        self.routes.insert(
            method.name(),
            Box::new(move |source, payload, context| {
                let request = method.decode_request(payload)?;
                handle(
                    source,
                    request,
                    Stream {
                        context,
                        item: std::marker::PhantomData,
                    },
                )?;
                Ok(context.reply(&v1::Empty {}))
            }),
        );
        self
    }

    /// Serves the registered ticket-source capability until the host closes.
    pub fn serve(
        self,
        input: impl Read,
        output: impl Write + Send + 'static,
        version: &str,
        transports: Vec<Transport>,
    ) -> Result<(), HandshakeError> {
        serve(
            input,
            output,
            &ServeOptions {
                version: version.to_owned(),
                capabilities: vec![v1::Capability {
                    name: CAPABILITY.to_owned(),
                    ..Default::default()
                }],
                transports,
            },
            Arc::new(self),
        )
    }
}

impl<S: Send + Sync + 'static> Handler for TicketSource<S> {
    fn call(
        &self,
        method: &str,
        request: Payload,
        context: &CallContext,
    ) -> Result<Payload, PluginError> {
        let route = self
            .routes
            .get(method)
            .ok_or_else(|| PluginError::unsupported(method))?;
        route(&self.source, &request, context)
    }
}

/// A typed output stream for one call. Return successfully to send the final
/// empty response, or return a structured error to end the stream.
pub struct Stream<'a, Item> {
    context: &'a CallContext,
    item: std::marker::PhantomData<fn(&Item)>,
}

impl<Item: prost::Message + Serialize> Stream<'_, Item> {
    /// Sends one item or reports a closed/cancelled connection.
    pub fn send(&self, item: &Item) -> Result<(), PluginError> {
        if self.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        self.context
            .send_item(item)
            .map_err(|_| PluginError::unavailable("the stream output is closed"))
    }

    pub fn is_cancelled(&self) -> bool {
        self.context.is_cancelled()
    }

    pub fn wait_cancelled(&self, timeout: Duration) -> bool {
        self.context.wait_cancelled(timeout)
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.context.deadline()
    }
}
