use super::{connection_credential_error, provider_from_read, provider_transfer_error};
use crate::routes::checkouts::checkout_lookup_error;
use crate::{AppState, api_error::ApiError};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_extsync::ConnectionRead;
use hotsheet_ticketing::ops::StoreReadBound;
use hotsheet_ticketing::wire::TicketRow;
use hotsheet_ticketing::{ProviderError, TicketQuery};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use serde::Serialize;

const PREVIEW_LIMIT: usize = 40;

#[derive(Serialize)]
pub(crate) struct ProviderQueueObservation {
    items: Vec<TicketRow>,
    truncated: bool,
    watch_ready: bool,
}

/// Read a linked GitHub queue preview on demand, independently of the Worker mailbox.
pub(crate) async fn observe_provider_queue(
    State(state): State<AppState>,
    Path((checkout, connection_id)): Path<(String, String)>,
) -> Result<Json<ProviderQueueObservation>, ApiError> {
    tokio::task::spawn_blocking(move || observe(&state, &checkout, &connection_id))
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
        .map(Json)
}

fn observe(
    state: &AppState,
    reference: &str,
    connection_id: &str,
) -> Result<ProviderQueueObservation, ApiError> {
    let checkout = state
        .checkout_registry
        .describe(reference)
        .map_err(checkout_lookup_error)?;
    let source = checkout.source(connection_id).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "source is not linked to this checkout",
        )
    })?;
    let unsupported = || {
        provider_transfer_error(ProviderError::Unsupported {
            connection_id: connection_id.into(),
            capability: "up_next",
        })
        .with_code("provider_queue_unsupported")
    };
    if !source.is_provider(ProviderKind::GitHub) {
        return Err(unsupported());
    }

    let registry = state.provider_config();
    let connection = registry
        .load()
        .map_err(provider_transfer_error)?
        .into_iter()
        .find(|connection| connection.id == connection_id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "linked GitHub source unavailable"))?;
    if connection.disabled {
        return Err(provider_transfer_error(ProviderError::Disabled {
            connection_id: connection_id.into(),
        })
        .with_code("provider_queue_disabled"));
    }
    let changed = || ApiError::new(StatusCode::CONFLICT, "checkout source binding changed");
    if connection.provider != source.provider || connection.locator != source.locator {
        return Err(changed());
    }
    let keys = state.key_registry();
    let read = ConnectionRead::capture(&registry, &connection, &keys)
        .map_err(connection_credential_error)?;
    let provider = provider_from_read(state, &read)?;
    let descriptor = provider.descriptor();
    if descriptor.connection_id != connection.id
        || descriptor.locator != connection.locator
        || !descriptor.is_provider(ProviderKind::GitHub)
    {
        return Err(changed());
    }
    if !descriptor.capabilities.up_next {
        return Err(unsupported());
    }
    let bound = StoreReadBound::new(Some(PREVIEW_LIMIT)).map_err(provider_transfer_error)?;
    let page = provider
        .query_page(
            &TicketQuery {
                open_only: true,
                up_next_only: true,
                ..TicketQuery::default()
            },
            None,
            bound.fetch_limit(),
        )
        .map_err(provider_transfer_error)?;
    let watch_ready = crate::github_webhooks::watch_ready(state, &connection);
    let current = state
        .checkout_registry
        .describe(reference)
        .map_err(checkout_lookup_error)?;
    if current.id != checkout.id || current.source(connection_id) != Some(source) {
        return Err(changed());
    }
    read.check().map_err(connection_credential_error)?;
    let mut tickets = page.items;
    let omitted_rows = bound
        .finish(&mut tickets)
        .map_err(provider_transfer_error)?;
    let truncated = omitted_rows || page.next_cursor.is_some();
    let items = tickets
        .iter()
        .map(|ticket| {
            let mut row = TicketRow::compact_from_api(ticket);
            row.set_connection(connection_id);
            row
        })
        .collect();
    Ok(ProviderQueueObservation {
        items,
        truncated,
        watch_ready,
    })
}
