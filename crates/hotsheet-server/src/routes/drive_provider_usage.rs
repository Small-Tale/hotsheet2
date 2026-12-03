//! The latest conversation context of one driven AI connection (HS2-6ZBZ9V).
//!
//! A Codex App Server turn reports its session's context through the typed
//! `thread/tokenUsage/updated` notification; the drive carries the last reading on the turn's
//! `Usage`. This keeps it per connection, under that connection's checkout-authorized route,
//! and announces a change so a reader refreshes without polling. Native identifiers and raw
//! counters stay out of the shared host and turn streams, and closing the chat forgets it.

use std::collections::HashMap;
use std::sync::Mutex;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use hotsheet_aitools::ConversationContext;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::provider_usage::UsageAvailability;
use hotsheet_ticketing::provider_usage::session::{
    SessionContextUsage, SessionUsageObservation, SessionUsageSnapshot,
};
use time::OffsetDateTime;

use crate::{AppState, ChangeEvent, api_error::ApiError};

#[derive(Default)]
pub(crate) struct DriveProviderUsage {
    observations: Mutex<HashMap<String, SessionUsageObservation>>,
}

impl DriveProviderUsage {
    /// Drop a closed connection's reading.
    pub(crate) fn forget(&self, connection_id: &str) {
        self.observations.lock_or_recover().remove(connection_id);
    }
}

/// A context-only session observation: subscription windows and spend are not reported by
/// this source, so they stay empty rather than inferred.
pub(crate) fn context_observation(
    context: &ConversationContext,
    observed_at_ms: u64,
) -> SessionUsageObservation {
    SessionUsageObservation {
        observed_at_ms,
        subscription: Default::default(),
        gateway_spend: None,
        context: Some(SessionContextUsage {
            observed_at_ms,
            availability: UsageAvailability::Available,
            context_window_tokens: context.context_window_tokens,
            used_tokens: context.used_tokens,
            used_percentage: None,
            remaining_percentage: None,
            total_input_tokens: context.total_input_tokens,
            total_output_tokens: context.total_output_tokens,
            current_usage: None,
        }),
    }
}

/// Keep a connection's newest context reading and announce it on the connection's store.
pub(crate) fn record_drive_context(
    state: &AppState,
    connection_id: &str,
    store: &str,
    context: &ConversationContext,
) {
    let observation = context_observation(context, time_ms(OffsetDateTime::now_utc()));
    state
        .drive_provider_usage
        .observations
        .lock_or_recover()
        .insert(connection_id.to_owned(), observation);
    state.emit(ChangeEvent {
        cursor: None,
        store: store.to_owned(),
        kind: "drive_provider_usage".into(),
        id: connection_id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        live: None,
        milestone: None,
    });
}

/// `GET /checkouts/{reference}/drive/connections/{id}/provider-usage`: the connection's latest
/// context reading, `observation: null` before its first report. A connection of another
/// checkout is not found here.
pub(crate) async fn read_drive_provider_usage(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<SessionUsageSnapshot>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|error| {
            let status = match error {
                hotsheet_ticketing::checkouts::CheckoutError::NotFound(_) => StatusCode::NOT_FOUND,
                hotsheet_ticketing::checkouts::CheckoutError::Ambiguous(_) => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            ApiError::new(status, error.to_string())
        })?;
    let project = std::path::PathBuf::from(checkout.root)
        .display()
        .to_string();
    let info = state
        .client_drives
        .get(&id)
        .ok()
        .filter(|info| info.project == project)
        .ok_or_else(|| ApiError::not_found(&id))?;
    let now = time_ms(OffsetDateTime::now_utc());
    let mut observation = state
        .drive_provider_usage
        .observations
        .lock_or_recover()
        .get(&id)
        .cloned();
    if let Some(observation) = &mut observation {
        observation.refresh_availability(now);
    }
    Ok(Json(SessionUsageSnapshot {
        provider: info.tool,
        as_of_ms: now,
        observation,
    }))
}

fn time_ms(time: OffsetDateTime) -> u64 {
    u64::try_from(time.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_6zbz9v_a_context_reading_reports_only_what_codex_measured() {
        let observation = context_observation(
            &ConversationContext {
                used_tokens: Some(1000),
                context_window_tokens: None,
                total_input_tokens: Some(5000),
                total_output_tokens: Some(700),
            },
            42,
        );
        assert_eq!(observation.observed_at_ms, 42);
        assert!(observation.subscription.buckets.is_empty());
        assert!(observation.gateway_spend.is_none());
        let context = observation.context.unwrap();
        assert_eq!(context.used_tokens, Some(1000));
        // No window and no percentages are invented.
        assert_eq!(context.context_window_tokens, None);
        assert_eq!(context.used_percentage, None);
        assert_eq!(context.remaining_percentage, None);
        assert_eq!(context.total_input_tokens, Some(5000));
        assert_eq!(context.total_output_tokens, Some(700));
        assert_eq!(context.availability, UsageAvailability::Available);
    }
}
