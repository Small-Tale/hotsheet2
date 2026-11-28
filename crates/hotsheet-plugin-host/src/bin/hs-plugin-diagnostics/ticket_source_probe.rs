//! HS2-5P32MR subprocess probe for ticket-source generation affinity.

use std::collections::HashMap;
use std::sync::Mutex;

use hotsheet_plugin_protocol::serve::{CallContext, Handler};
use hotsheet_plugin_protocol::ticket_source::method;
use hotsheet_plugin_protocol::{Payload, PluginError, code, v1};

#[derive(Default)]
pub struct TicketSourceProbe {
    counts: Mutex<HashMap<String, usize>>,
}

impl TicketSourceProbe {
    fn count(&self, connection_id: &str) -> Result<usize, PluginError> {
        self.counts
            .lock()
            .expect("ticket-source probe mutex")
            .get(connection_id)
            .copied()
            .ok_or_else(|| PluginError::invalid_argument("configuration missing in this process"))
    }
}

impl Handler for TicketSourceProbe {
    fn call(
        &self,
        name: &str,
        payload: Payload,
        context: &CallContext,
    ) -> Result<Payload, PluginError> {
        if name == method::CONFIGURE.name() {
            let configuration = method::CONFIGURE.decode_request(&payload)?;
            if let Some(value) = configuration.credentials.get("rejected_test_value") {
                // Deliberate probe of the host's protection against a bad diagnostic.
                return Err(PluginError::new(code::AUTHENTICATION, value));
            }
            *self
                .counts
                .lock()
                .expect("ticket-source probe mutex")
                .entry(configuration.connection_id)
                .or_default() += 1;
            return Ok(context.reply(&v1::Empty {}));
        }
        if name == method::DESCRIBE.name() {
            let request = method::DESCRIBE.decode_request(&payload)?;
            let count = self.count(&request.connection_id)?;
            return Ok(context.reply(&v1::TicketSourceDescription {
                connection_id: request.connection_id,
                features: vec![count.to_string()],
                query_fields: Vec::new(),
            }));
        }
        if name == method::WATCH.name() {
            let request = method::WATCH.decode_request(&payload)?;
            self.count(&request.connection_id)?;
            context
                .send_item(&v1::TicketSourceChange {
                    ticket: Some(v1::TicketSourceRef {
                        connection_id: request.connection_id,
                        native_id: "007".into(),
                    }),
                    kind: v1::TicketSourceChangeKind::Upsert as i32,
                    cursor: request.cursor.unwrap_or_default(),
                })
                .map_err(|error| PluginError::unavailable(error.to_string()))?;
            return Ok(context.reply(&v1::Empty {}));
        }
        Err(PluginError::unsupported(name))
    }
}
