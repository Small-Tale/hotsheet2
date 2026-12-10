//! Connection identities carried by the generated ticket-source request shapes.

use hotsheet_plugin_protocol::v1;

/// The primary provider connection a typed request is allowed to act on.
pub trait ScopedTicketSourceRequest {
    fn provider_connection_id(&self) -> Option<&str>;

    /// Secret values the request carries, redacted from the plugin's stderr, logs and
    /// errors once sent (HS2-C5XDRN).
    fn secret_values(&self) -> Vec<&str> {
        Vec::new()
    }
}

macro_rules! direct_scope {
    ($($request:ident),+ $(,)?) => {$(
        impl ScopedTicketSourceRequest for v1::$request {
            fn provider_connection_id(&self) -> Option<&str> {
                Some(&self.connection_id)
            }
        }
    )+};
}

macro_rules! nested_scope {
    ($field:ident: $($request:ident),+ $(,)?) => {$(
        impl ScopedTicketSourceRequest for v1::$request {
            fn provider_connection_id(&self) -> Option<&str> {
                self.$field.as_ref()?.provider_connection_id()
            }
        }
    )+};
}

direct_scope!(
    TicketSourceConfigureRequest,
    TicketSourceDescribeRequest,
    TicketSourceParseNativeIdRequest,
    TicketSourceRef,
    TicketSourceWatchRequest,
    TicketSourceQueryRequest,
    TicketSourceQueryPageRequest,
    TicketSourceQueryAfterRequest,
    TicketSourceSummaryRequest,
    TicketSourceCreateRequest,
    TicketSourceClaimNextRequest,
    TicketSourceUploadRef,
    TicketSourceSetGroupOfMembersRequest,
    TicketSourceFindTransferRequest,
    TicketSourceWebhookRequest,
    TicketSourceBeginAuthRequest,
);

impl ScopedTicketSourceRequest for v1::TicketSourceCompleteAuthRequest {
    fn provider_connection_id(&self) -> Option<&str> {
        Some(&self.connection_id)
    }

    fn secret_values(&self) -> Vec<&str> {
        self.input.values().map(String::as_str).collect()
    }
}

nested_scope!(
    ticket:
    TicketSourceGetAttachmentRequest,
    TicketSourceUpdateRequest,
    TicketSourceCloseRequest,
    TicketSourceAssignRequest,
    TicketSourceAddNoteRequest,
    TicketSourceNoteRequest,
    TicketSourceReleaseRequest,
    TicketSourceRenewRequest,
    TicketSourceAdvisoryClaimsRequest,
    TicketSourceBeginAttachmentUploadRequest,
    TicketSourceSetAttachmentMarkupRequest,
    TicketSourceDeleteAttachmentRequest,
    TicketSourceTimedTicketRequest,
    TicketSourceRateAiContentRequest,
);
nested_scope!(note: TicketSourceEditNoteRequest);
nested_scope!(scope: TicketSourceAppendAdvisoryClaimEventRequest);
nested_scope!(upload: TicketSourceUploadChunkRequest);

impl ScopedTicketSourceRequest for v1::TicketSourceNotWorkingRequest {
    fn provider_connection_id(&self) -> Option<&str> {
        let id = self.ticket.as_ref()?.provider_connection_id()?;
        self.evidence
            .iter()
            .all(|evidence| {
                evidence
                    .upload
                    .as_ref()
                    .and_then(ScopedTicketSourceRequest::provider_connection_id)
                    == Some(id)
            })
            .then_some(id)
    }
}
