//! Runtime dispatch into the existing first-party TicketProvider mutation methods.

use hotsheet_model::{CloseReason, ReviewRequest, Timestamp};
use hotsheet_plugin_host::ticket_source_mapping::{
    decode_add_note, decode_create, decode_edit_note, decode_update, encode_mutation_timing,
};
use hotsheet_plugin_host::ticket_source_ticket::decode_attachment;
use hotsheet_plugin_protocol::serve::CallContext;
use hotsheet_plugin_protocol::ticket_source::{ATTACHMENT_ID_FIELD, TICKET_ID_FIELD};
use hotsheet_plugin_protocol::{PluginError, code, v1};
use hotsheet_ticketing::advisory_claim::{
    AdvisoryClaimEvent, AdvisoryClaimEventKind, AdvisoryClaimProjection,
};
use hotsheet_ticketing::store::AttachmentMarkup;
use hotsheet_ticketing::wire::ApiTicket;
use hotsheet_ticketing::{ProviderError, ProviderPurgeOutcome, TicketProvider, TicketRef};
use serde::de::{DeserializeOwned, value::StringDeserializer};

use super::{TicketSourceDispatcher, encode_scoped_ticket, provider_error};

const CHUNK_SIZE: usize = 1024 * 1024;

impl TicketSourceDispatcher {
    pub(super) fn summary(
        &self,
        request: v1::TicketSourceSummaryRequest,
    ) -> Result<v1::TicketSourceSummary, PluginError> {
        let result = self
            .provider(&request.connection_id)?
            .summary(&request.now, &request.day_starts)
            .map_err(provider_error)?;
        Ok(v1::TicketSourceSummary {
            total: result.total,
            queued: result.queued,
            backlog: result.backlog,
            archive: result.archive,
            trash: result.trash,
            open: result.open,
            up_next: result.up_next,
            active: result.active,
            started: result.started,
            verified: result.verified,
            completed_today: result.completed_today,
            completion_trend: result.completion_trend,
            remote_active: result.remote_active,
        })
    }

    pub(super) fn create(
        &self,
        request: v1::TicketSourceCreateRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let connection_id = request.connection_id.clone();
        let (context, draft) = decode_create(request)?;
        let ticket = self
            .provider(&connection_id)?
            .create(context, draft)
            .map_err(provider_error)?;
        encode_scoped_ticket(&connection_id, ticket)
    }

    pub(super) fn update(
        &self,
        request: v1::TicketSourceUpdateRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let (ticket, now, patch) = decode_update(request)?;
        self.with_ticket(Some(ticket), |provider, native_id| {
            provider.update(native_id, now, patch)
        })
    }

    pub(super) fn update_timed(
        &self,
        request: v1::TicketSourceUpdateRequest,
    ) -> Result<v1::TicketSourceUpdateResult, PluginError> {
        let (ticket, now, patch) = decode_update(request)?;
        let ticket = reference(Some(ticket))?;
        let provider = self.provider(&ticket.connection_id)?;
        let (reply, timing) = provider
            .update_timed(&ticket.native_id, now, patch)
            .map_err(provider_error)?;
        Ok(v1::TicketSourceUpdateResult {
            ticket: Some(scoped_mutation_reply(&ticket, reply)?),
            timing: Some(encode_mutation_timing(timing)),
        })
    }

    pub(super) fn close(
        &self,
        request: v1::TicketSourceCloseRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let reason: CloseReason = enum_value("close reason", request.reason)?;
        self.with_ticket(request.ticket, |provider, native_id| {
            provider.close(
                native_id,
                Timestamp::new(request.now),
                reason,
                request.duplicate_of,
            )
        })
    }

    pub(super) fn assign(
        &self,
        request: v1::TicketSourceAssignRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let reviews = request
            .reviews
            .into_iter()
            .map(|review| {
                Ok(ReviewRequest {
                    who: review.who,
                    kind: enum_value("review kind", review.kind)?,
                    by: review.by.parse().map_err(|_| invalid("review author"))?,
                    at: Timestamp::new(review.at),
                    requested_by: review.requested_by,
                })
            })
            .collect::<Result<_, PluginError>>()?;
        self.with_ticket(request.ticket, |provider, native_id| {
            provider.assign(
                native_id,
                Timestamp::new(request.now),
                request.assignees.map(|assignees| assignees.values),
                reviews,
            )
        })
    }

    pub(super) fn add_note(
        &self,
        request: v1::TicketSourceAddNoteRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let ticket = request.ticket.clone();
        let (mutation, kind, metadata, text) = decode_add_note(request)?;
        self.with_ticket(ticket, |provider, native_id| {
            provider.add_note_with_metadata(native_id, mutation, kind, metadata, text)
        })
    }

    pub(super) fn edit_note(
        &self,
        request: v1::TicketSourceEditNoteRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let note = request
            .note
            .clone()
            .ok_or_else(|| invalid("note identity"))?;
        let edit = decode_edit_note(request)?;
        self.with_ticket(note.ticket, |provider, native_id| {
            provider.edit_note_with_metadata(
                native_id,
                &note.note_id,
                Timestamp::new(note.now),
                edit,
            )
        })
    }

    pub(super) fn delete_note(
        &self,
        request: v1::TicketSourceNoteRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        self.with_ticket(request.ticket, |provider, native_id| {
            provider.delete_note(native_id, &request.note_id, Timestamp::new(request.now))
        })
    }

    pub(super) fn claim_next(
        &self,
        request: v1::TicketSourceClaimNextRequest,
    ) -> Result<v1::TicketSourceMaybeTicket, PluginError> {
        let provider = self.provider(&request.connection_id)?;
        let ticket = provider
            .claim_next(
                Timestamp::new(request.now),
                Timestamp::new(request.lease_expires),
                &request.worker,
                request.label,
            )
            .map_err(provider_error)?;
        Ok(v1::TicketSourceMaybeTicket {
            ticket: ticket
                .map(|ticket| encode_scoped_ticket(&request.connection_id, ticket))
                .transpose()?,
        })
    }

    pub(super) fn release(
        &self,
        request: v1::TicketSourceReleaseRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        self.with_ticket(request.ticket, |provider, native_id| {
            provider.release(
                native_id,
                Timestamp::new(request.now),
                &request.worker,
                request.force,
            )
        })
    }

    pub(super) fn renew(
        &self,
        request: v1::TicketSourceRenewRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        self.with_ticket(request.ticket, |provider, native_id| {
            provider.renew(
                native_id,
                Timestamp::new(request.now),
                Timestamp::new(request.lease_expires),
                &request.worker,
            )
        })
    }

    pub(super) fn advisory_claims(
        &self,
        request: v1::TicketSourceAdvisoryClaimsRequest,
    ) -> Result<v1::TicketSourceAdvisoryProjection, PluginError> {
        let ticket = reference(request.ticket)?;
        let result = self
            .provider(&ticket.connection_id)?
            .advisory_claims(
                &ticket.native_id,
                request.now_unix_ms,
                request.skew_allowance_ms,
            )
            .map_err(provider_error)?;
        Ok(advisory_projection(result))
    }

    pub(super) fn append_advisory_claim_event(
        &self,
        request: v1::TicketSourceAppendAdvisoryClaimEventRequest,
    ) -> Result<v1::TicketSourceAdvisoryProjection, PluginError> {
        use v1::ticket_source_append_advisory_claim_event_request::Event;
        let scope = request
            .scope
            .ok_or_else(|| invalid("advisory claim scope"))?;
        let ticket = reference(scope.ticket)?;
        let kind = match request
            .event
            .ok_or_else(|| invalid("advisory claim event"))?
        {
            Event::ClaimExpiresUnixMs(expires_unix_ms) => {
                AdvisoryClaimEventKind::Claim { expires_unix_ms }
            }
            Event::RenewExpiresUnixMs(expires_unix_ms) => {
                AdvisoryClaimEventKind::Renew { expires_unix_ms }
            }
            Event::Release(_) => AdvisoryClaimEventKind::Release,
        };
        let event = AdvisoryClaimEvent {
            ticket: TicketRef {
                connection_id: ticket.connection_id.clone(),
                native_id: ticket.native_id.clone(),
            },
            worker: request.worker,
            operation_id: request.operation_id,
            provider_order: 0,
            kind,
        };
        let replies = self
            .provider(&ticket.connection_id)?
            .append_advisory_claim_event(
                &ticket.native_id,
                &event,
                scope.now_unix_ms,
                scope.skew_allowance_ms,
            )
            .map_err(provider_error)?;
        Ok(advisory_projection(replies))
    }

    pub(super) fn restore(
        &self,
        request: v1::TicketSourceTimedTicketRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        self.with_ticket(request.ticket, |provider, native_id| {
            provider.restore(native_id, Timestamp::new(request.now))
        })
    }

    pub(super) fn purge_trashed(
        &self,
        request: v1::TicketSourceRef,
    ) -> Result<v1::TicketSourcePurgeOutcome, PluginError> {
        use v1::ticket_source_purge_outcome::Outcome;
        let request = reference(Some(request))?;
        let result = self
            .provider(&request.connection_id)?
            .purge_trashed(&request.native_id)
            .map_err(provider_error)?;
        Ok(v1::TicketSourcePurgeOutcome {
            outcome: Some(match result {
                ProviderPurgeOutcome::Purged => Outcome::Purged(v1::Empty {}),
                ProviderPurgeOutcome::Retained { message } => Outcome::RetainedReason(message),
            }),
        })
    }

    pub(super) fn find_transfer(
        &self,
        request: v1::TicketSourceFindTransferRequest,
    ) -> Result<v1::TicketSourceMaybeTicket, PluginError> {
        let ticket = self
            .provider(&request.connection_id)?
            .find_transfer(&request.operation_id)
            .map_err(provider_error)?;
        Ok(v1::TicketSourceMaybeTicket {
            ticket: ticket
                .map(|ticket| encode_scoped_ticket(&request.connection_id, ticket))
                .transpose()?,
        })
    }

    pub(super) fn assign_current_user(
        &self,
        request: v1::TicketSourceRef,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        self.with_ticket(Some(request), |provider, native_id| {
            provider.assign_current_user(native_id)
        })
    }

    pub(super) fn set_attachment_markup(
        &self,
        request: v1::TicketSourceSetAttachmentMarkupRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let metadata = decode_attachment(v1::TicketSourceAttachment {
            annotations: request.annotations,
            crop: request.crop,
            ..Default::default()
        })?;
        let ticket = reference(request.ticket)?;
        let provider = self.provider(&ticket.connection_id)?;
        let updated = provider
            .set_attachment_markup(
                &ticket.native_id,
                &request.attachment_id,
                request.expected_revision.as_deref(),
                AttachmentMarkup {
                    annotations: metadata.annotations,
                    crop: metadata.crop,
                },
            )
            .map_err(|error| match error {
                ProviderError::Conflict { message, .. }
                    if crate::attachment_crop::public_markup_conflict(&message) =>
                {
                    PluginError::new(code::CONFLICT, message)
                }
                ProviderError::NotFound { native_id, .. } if native_id == request.attachment_id => {
                    PluginError::new(code::NOT_FOUND, ATTACHMENT_ID_FIELD)
                }
                error => attachment_mutation_error(error, &request.attachment_id),
            })?;
        scoped_mutation_reply(&ticket, updated)
    }

    pub(super) fn delete_attachment(
        &self,
        request: v1::TicketSourceDeleteAttachmentRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let ticket = reference(request.ticket)?;
        let provider = self.provider(&ticket.connection_id)?;
        let updated = provider
            .delete_attachment(
                &ticket.native_id,
                &request.attachment_id,
                Timestamp::new(request.now),
            )
            .map_err(|error| attachment_mutation_error(error, &request.attachment_id))?;
        scoped_mutation_reply(&ticket, updated)
    }

    pub(super) fn get_attachment(
        &self,
        request: v1::TicketSourceGetAttachmentRequest,
        context: &CallContext,
    ) -> Result<v1::Empty, PluginError> {
        let ticket = reference(request.ticket)?;
        let provider = self.provider(&ticket.connection_id)?;
        let result = if request.original {
            provider.attachment_original_bytes(&ticket.native_id, &request.attachment_id)
        } else {
            provider.attachment_bytes(&ticket.native_id, &request.attachment_id)
        }
        .map_err(provider_error)?;
        for (index, chunk) in result.chunks(CHUNK_SIZE).enumerate() {
            if context.is_cancelled() {
                return Err(PluginError::cancelled());
            }
            context
                .send_item(&v1::TicketSourceChunk {
                    offset: (index * CHUNK_SIZE) as u64,
                    data: chunk.to_vec(),
                })
                .map_err(|_| PluginError::unavailable("attachment stream closed"))?;
        }
        Ok(v1::Empty {})
    }

    fn with_ticket(
        &self,
        ticket: Option<v1::TicketSourceRef>,
        call: impl FnOnce(&dyn TicketProvider, &str) -> Result<ApiTicket, ProviderError>,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let ticket = reference(ticket)?;
        let provider = self.provider(&ticket.connection_id)?;
        let reply = call(provider.as_ref(), &ticket.native_id).map_err(provider_error)?;
        scoped_mutation_reply(&ticket, reply)
    }
}

fn attachment_mutation_error(error: ProviderError, attachment_id: &str) -> PluginError {
    match error {
        ProviderError::InvalidNativeId { id, .. } => {
            let field = if id == attachment_id {
                ATTACHMENT_ID_FIELD
            } else {
                TICKET_ID_FIELD
            };
            PluginError::new(code::INVALID_NATIVE_ID, field)
        }
        error => provider_error(error),
    }
}

fn scoped_mutation_reply(
    ticket: &v1::TicketSourceRef,
    reply: ApiTicket,
) -> Result<v1::TicketSourceTicket, PluginError> {
    if reply.native_id != ticket.native_id {
        return Err(PluginError::internal(
            "provider returned a different native ticket",
        ));
    }
    encode_scoped_ticket(&ticket.connection_id, reply)
}

fn reference(ticket: Option<v1::TicketSourceRef>) -> Result<v1::TicketSourceRef, PluginError> {
    let ticket = ticket.ok_or_else(|| invalid("qualified ticket identity"))?;
    if ticket.connection_id.is_empty() || ticket.native_id.trim().is_empty() {
        return Err(invalid("qualified ticket identity"));
    }
    Ok(ticket)
}

fn advisory_projection(result: AdvisoryClaimProjection) -> v1::TicketSourceAdvisoryProjection {
    v1::TicketSourceAdvisoryProjection {
        claims: result
            .claims
            .into_iter()
            .map(|claim| v1::TicketSourceAdvisoryClaim {
                worker: claim.worker,
                operation_id: claim.operation_id,
                expires_unix_ms: claim.expires_unix_ms,
            })
            .collect(),
        conflicted: result.conflicted,
        invalid_markers: result.invalid_markers as u64,
    }
}

fn enum_value<T: DeserializeOwned>(field: &str, value: String) -> Result<T, PluginError> {
    T::deserialize(StringDeserializer::<serde::de::value::Error>::new(value))
        .map_err(|_| invalid(field))
}

fn invalid(field: &str) -> PluginError {
    PluginError::invalid_argument(format!("invalid ticket-source {field}"))
}
