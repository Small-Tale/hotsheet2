//! Credential-free semantic checks for an installed ticket-source plugin.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use hotsheet_plugin_host::ticket_source_ticket::decode_ticket;
use hotsheet_plugin_host::{PluginHost, TicketSourceSession};
use hotsheet_plugin_protocol::ticket_source::{
    VERIFICATION_CONNECTION_ID, VERIFICATION_LOCATOR, method,
};
use hotsheet_plugin_protocol::{PluginError, code, v1};

const TICKET_LIMIT: u32 = 8;
const CHANGE_LIMIT: usize = 32;
const WATCH_DEADLINE: Duration = Duration::from_secs(10);

pub(super) fn check(host: &Arc<PluginHost>, plugin: &str) -> Result<(), String> {
    let session = host
        .configure_ticket_source(
            plugin,
            Arc::new(v1::TicketSourceConfigureRequest {
                connection_id: connection_id(),
                locator: VERIFICATION_LOCATOR.to_owned(),
                settings: Default::default(),
                credentials: Default::default(),
            }),
        )
        .map_err(failure("Configure"))?;
    let description = session
        .call(
            &method::DESCRIBE,
            &v1::TicketSourceDescribeRequest {
                connection_id: connection_id(),
            },
            None,
        )
        .map_err(failure("Describe"))?;
    if description.connection_id != VERIFICATION_CONNECTION_ID {
        return Err("ticket_source.Describe returned another connection".to_owned());
    }
    let response = session
        .call(
            &method::QUERY,
            &v1::TicketSourceQueryRequest {
                connection_id: connection_id(),
                limit: Some(TICKET_LIMIT),
                ..Default::default()
            },
            None,
        )
        .map_err(failure("Query"))?;
    if response.tickets.is_empty() || response.tickets.len() > TICKET_LIMIT as usize {
        return Err("ticket_source.Query did not return a bounded synthetic fixture".to_owned());
    }
    let mut ids = HashSet::new();
    for ticket in response.tickets {
        let ticket = decode_ticket(VERIFICATION_CONNECTION_ID, ticket).map_err(failure("Query"))?;
        if !ids.insert(ticket.native_id.clone()) {
            return Err("ticket_source.Query returned a duplicate fixture ticket".to_owned());
        }
        let reference = session
            .call(
                &method::PARSE_NATIVE_ID,
                &v1::TicketSourceParseNativeIdRequest {
                    connection_id: connection_id(),
                    input: ticket.native_id.clone(),
                },
                None,
            )
            .map_err(failure("ParseNativeId"))?;
        if reference.connection_id != VERIFICATION_CONNECTION_ID
            || reference.native_id != ticket.native_id
        {
            return Err(
                "ticket_source.ParseNativeId changed the fixture ticket identity".to_owned(),
            );
        }
        let fetched = session
            .call(&method::GET, &reference, None)
            .and_then(|ticket| decode_ticket(VERIFICATION_CONNECTION_ID, ticket))
            .map_err(failure("Get"))?;
        if fetched.native_id != ticket.native_id || fetched.title != ticket.title {
            return Err("ticket_source.Get disagreed with the fixture query".to_owned());
        }
    }
    if description
        .features
        .iter()
        .any(|feature| feature == "watch")
    {
        check_watch(&session)?;
    }
    Ok(())
}

fn check_watch(session: &TicketSourceSession) -> Result<(), String> {
    let mut stream = session
        .stream(
            &method::WATCH,
            &v1::TicketSourceWatchRequest {
                connection_id: connection_id(),
                cursor: None,
            },
            Some(WATCH_DEADLINE),
        )
        .map_err(failure("Watch"))?;
    let mut cursors = HashSet::new();
    let mut last = None;
    for event in stream.by_ref() {
        let event = event.map_err(failure("Watch"))?;
        let valid_reference = event.ticket.is_some_and(|ticket| {
            ticket.connection_id == VERIFICATION_CONNECTION_ID && !ticket.native_id.is_empty()
        });
        let valid_kind = matches!(
            v1::TicketSourceChangeKind::try_from(event.kind),
            Ok(v1::TicketSourceChangeKind::Upsert | v1::TicketSourceChangeKind::Delete)
        );
        if !valid_reference
            || !valid_kind
            || event.cursor.is_empty()
            || !cursors.insert(event.cursor.clone())
        {
            return Err(
                "ticket_source.Watch returned an invalid fixture event or cursor".to_owned(),
            );
        }
        if cursors.len() > CHANGE_LIMIT {
            return Err("ticket_source.Watch exceeded the fixture event limit".to_owned());
        }
        last = Some(event.cursor);
    }
    stream.finish().map_err(failure("Watch"))?;
    let cursor =
        last.ok_or_else(|| "ticket_source.Watch did not return a fixture event".to_owned())?;
    let mut resumed = session
        .stream(
            &method::WATCH,
            &v1::TicketSourceWatchRequest {
                connection_id: connection_id(),
                cursor: Some(cursor),
            },
            Some(WATCH_DEADLINE),
        )
        .map_err(failure("Watch"))?;
    if let Some(event) = resumed.next() {
        event.map_err(failure("Watch"))?;
        return Err(
            "ticket_source.Watch returned more events after the final fixture cursor".to_owned(),
        );
    }
    resumed.finish().map_err(failure("Watch"))?;
    Ok(())
}

fn connection_id() -> String {
    VERIFICATION_CONNECTION_ID.to_owned()
}

fn failure(method: &'static str) -> impl FnOnce(PluginError) -> String {
    move |error| {
        let code = code::ALL
            .iter()
            .copied()
            .find(|code| *code == error.code)
            .unwrap_or("unknown_error");
        format!("ticket_source.{method} failed ({code})")
    }
}
