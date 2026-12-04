//! A read-only synthetic source with one ticket and a finite change replay.

use std::collections::HashSet;
use std::io;
use std::sync::RwLock;

use hotsheet_plugin_protocol::ticket_source::QUERY_AFTER_FEATURE;
use hotsheet_ticket_source_sdk::{
    CallContext, PluginError, Stream, TicketSource, Transport, VERIFICATION_CONNECTION_ID,
    VERIFICATION_LOCATOR, code, method, v1,
};

const LOCATOR: &str = "memory://sample";
const TICKET_ID: &str = "SAMPLE-1";
const CURSOR: &str = "sample-upsert";
const SAMPLE_TIME: &str = "2026-01-01T00:00:00Z";

#[derive(Default)]
struct Sample {
    connections: RwLock<HashSet<String>>,
}

impl Sample {
    fn configure(
        &self,
        request: v1::TicketSourceConfigureRequest,
        _: &CallContext,
    ) -> Result<v1::Empty, PluginError> {
        let expected_locator = if request.connection_id == VERIFICATION_CONNECTION_ID {
            VERIFICATION_LOCATOR
        } else {
            LOCATOR
        };
        if request.connection_id.trim().is_empty()
            || request.locator != expected_locator
            || !request.settings.is_empty()
            || !request.credentials.is_empty()
        {
            return Err(PluginError::invalid_argument(
                "the sample requires its own locator and no settings or credentials",
            ));
        }
        self.connections
            .write()
            .map_err(|_| PluginError::internal("sample configuration lock is unavailable"))?
            .insert(request.connection_id);
        Ok(v1::Empty {})
    }

    fn confirm_scope(&self, id: &str) -> Result<(), PluginError> {
        let connections = self
            .connections
            .read()
            .map_err(|_| PluginError::internal("sample configuration lock is unavailable"))?;
        if connections.contains(id) {
            return Ok(());
        }
        Err(PluginError::new(
            code::NOT_FOUND,
            "connection is not configured",
        ))
    }

    fn describe(
        &self,
        request: v1::TicketSourceDescribeRequest,
        _: &CallContext,
    ) -> Result<v1::TicketSourceDescription, PluginError> {
        self.confirm_scope(&request.connection_id)?;
        Ok(v1::TicketSourceDescription {
            connection_id: request.connection_id,
            features: vec!["watch".to_owned(), QUERY_AFTER_FEATURE.to_owned()],
            query_fields: Vec::new(),
        })
    }

    fn parse(
        &self,
        request: v1::TicketSourceParseNativeIdRequest,
        _: &CallContext,
    ) -> Result<v1::TicketSourceRef, PluginError> {
        self.confirm_scope(&request.connection_id)?;
        if request.input != TICKET_ID {
            return Err(PluginError::invalid_argument(
                "unrecognized sample ticket reference",
            ));
        }
        Ok(ticket_ref(request.connection_id))
    }

    fn query(
        &self,
        request: v1::TicketSourceQueryRequest,
        _: &CallContext,
    ) -> Result<v1::TicketSourceTickets, PluginError> {
        self.confirm_scope(&request.connection_id)?;
        unfiltered_order(request.filters)?;
        if request.page_after.is_some() || request.after_key.is_some() {
            return Err(PluginError::unsupported(
                "sample query filter or pagination",
            ));
        }
        let tickets = if request.limit == Some(0) {
            Vec::new()
        } else {
            vec![ticket(request.connection_id)]
        };
        Ok(v1::TicketSourceTickets { tickets })
    }

    fn query_after(
        &self,
        request: v1::TicketSourceQueryAfterRequest,
        _: &CallContext,
    ) -> Result<v1::TicketSourceKeysetPage, PluginError> {
        self.confirm_scope(&request.connection_id)?;
        let (sort, descending) = unfiltered_order(request.filters)?;
        let has_candidate = request
            .after
            .is_none_or(|after| comes_after(&request.connection_id, &sort, descending, after));
        let mut items = Vec::new();
        if has_candidate && request.limit != 0 {
            items.push(v1::TicketSourceKeysetItem {
                ticket: Some(ticket(request.connection_id)),
                resume: None,
            });
        }
        Ok(v1::TicketSourceKeysetPage {
            items,
            exhausted: !has_candidate || request.limit != 0,
        })
    }

    fn summary(
        &self,
        request: v1::TicketSourceSummaryRequest,
        _: &CallContext,
    ) -> Result<v1::TicketSourceSummary, PluginError> {
        self.confirm_scope(&request.connection_id)?;
        Ok(v1::TicketSourceSummary {
            total: 1,
            queued: 1,
            open: 1,
            completion_trend: vec![0; request.day_starts.len().saturating_sub(1)],
            ..Default::default()
        })
    }

    fn get(
        &self,
        reference: v1::TicketSourceRef,
        _: &CallContext,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        self.confirm_scope(&reference.connection_id)?;
        if reference.native_id != TICKET_ID {
            return Err(PluginError::new(
                code::NOT_FOUND,
                "sample ticket does not exist",
            ));
        }
        Ok(ticket(reference.connection_id))
    }

    fn watch(
        &self,
        request: v1::TicketSourceWatchRequest,
        stream: Stream<'_, v1::TicketSourceChange>,
    ) -> Result<(), PluginError> {
        self.confirm_scope(&request.connection_id)?;
        match request.cursor.as_deref() {
            None => stream.send(&v1::TicketSourceChange {
                ticket: Some(ticket_ref(request.connection_id)),
                kind: v1::TicketSourceChangeKind::Upsert as i32,
                cursor: CURSOR.to_owned(),
            }),
            Some(CURSOR) => Ok(()),
            Some(_) => Err(PluginError::invalid_argument("unrecognized sample cursor")),
        }
    }
}

/// The sample is unfiltered and implements the shared identity and timestamp orders.
fn unfiltered_order(
    filters: Option<v1::TicketSourceFilters>,
) -> Result<(String, bool), PluginError> {
    let mut filters = filters.unwrap_or_default();
    let sort = filters.sort.take().unwrap_or_else(|| "id".into());
    let descending = std::mem::take(&mut filters.descending);
    if filters != v1::TicketSourceFilters::default()
        || !matches!(sort.as_str(), "id" | "created" | "updated")
    {
        return Err(PluginError::unsupported("sample query filter or order"));
    }
    Ok((sort, descending))
}

fn comes_after(
    connection_id: &str,
    sort: &str,
    descending: bool,
    after: v1::TicketSourceMergeKey,
) -> bool {
    let prior = after.ticket.unwrap_or_default();
    let order = match sort {
        "created" => SAMPLE_TIME.cmp(&after.created_at),
        "updated" => SAMPLE_TIME.cmp(&after.updated_at),
        _ => std::cmp::Ordering::Equal,
    }
    .then_with(|| TICKET_ID.cmp(&prior.native_id))
    .then_with(|| {
        format!("{connection_id}:{TICKET_ID}")
            .cmp(&format!("{}:{}", prior.connection_id, prior.native_id))
    });
    if descending {
        order.is_lt()
    } else {
        order.is_gt()
    }
}

fn ticket_ref(connection_id: String) -> v1::TicketSourceRef {
    v1::TicketSourceRef {
        connection_id,
        native_id: TICKET_ID.to_owned(),
    }
}

fn ticket(connection_id: String) -> v1::TicketSourceTicket {
    v1::TicketSourceTicket {
        ticket: Some(ticket_ref(connection_id)),
        slug: TICKET_ID.to_owned(),
        title: "Synthetic ticket".to_owned(),
        details: "In-memory sample".to_owned(),
        category: "task".to_owned(),
        priority: "default".to_owned(),
        status: "not_started".to_owned(),
        created_at: SAMPLE_TIME.to_owned(),
        updated_at: SAMPLE_TIME.to_owned(),
        created_by: Some(v1::TicketSourceActor {
            role: "system".to_owned(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    TicketSource::new(Sample::default())
        .unary(&method::CONFIGURE, Sample::configure)
        .unary(&method::DESCRIBE, Sample::describe)
        .unary(&method::PARSE_NATIVE_ID, Sample::parse)
        .unary(&method::QUERY, Sample::query)
        .unary(&method::QUERY_AFTER, Sample::query_after)
        .unary(&method::SUMMARY, Sample::summary)
        .unary(&method::GET, Sample::get)
        .stream(&method::WATCH, Sample::watch)
        .serve(
            io::stdin().lock(),
            io::stdout(),
            env!("CARGO_PKG_VERSION"),
            vec![Transport::Protobuf, Transport::Json],
        )?;
    Ok(())
}
