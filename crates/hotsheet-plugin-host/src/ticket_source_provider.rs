//! A provider-neutral TicketProvider backed by a runtime-loaded ticket-source plugin.

use std::io::{self, ErrorKind};
use std::sync::Arc;

use hotsheet_model::{AiFeedback, CloseReason, NoteActor, NoteKind, ReviewRequest, Timestamp};
use hotsheet_plugin_protocol::ticket_source::{
    ASSIGN_CURRENT_USER_FEATURE, ATTACHMENT_DELETE_IDS_FEATURE, ATTACHMENT_ID_FIELD,
    ATTACHMENT_MARKUP_FEATURE, ATTACHMENT_READ_FEATURE, ATTACHMENT_UPLOAD_FEATURE,
    COMPOUND_NOTE_APPEND_FEATURE, FIND_TRANSFER_FEATURE, GET_RESOLVED_FEATURE,
    PURGE_TRASHED_FEATURE, QUERY_AFTER_FEATURE, QUERY_PAGE_FEATURE, QUERY_STREAM_FEATURE,
    RESOLVE_NATIVE_ID_FEATURE, RESTORE_FEATURE, SUMMARY_FEATURE, TICKET_ID_FIELD,
    UPDATE_TIMING_FEATURE, UnaryMethod, method,
};
use hotsheet_plugin_protocol::{PluginError, code, v1};
use hotsheet_ticketing::advisory_claim::{
    AdvisoryClaimEvent, AdvisoryClaimEventKind, AdvisoryClaimProjection,
};
use hotsheet_ticketing::checkout_order::MergeKey;
use hotsheet_ticketing::ops::{NoteEditInput, NoteMetadataInput};
use hotsheet_ticketing::provider::{
    ISSUE_CHANGED_SINCE_READ, ProviderMutationTiming, canonical_native_id_matches,
    validate_resolved_ticket_detail,
};
use hotsheet_ticketing::store::AttachmentMarkup;
use hotsheet_ticketing::wire::{ApiAttachment, ApiTicket};
use hotsheet_ticketing::{
    AiFeedbackRecord, MutationContext, OpError, ProviderDescriptor, ProviderDraft, ProviderError,
    ProviderKeysetItem, ProviderKeysetPage, ProviderPatch, ProviderPurgeOutcome,
    ProviderTicketPage, ProviderTicketSummary, StoreError, TicketProvider, TicketQuery,
};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use serde::{Serialize, de::DeserializeOwned};

use crate::ticket_source_mapping::{
    capabilities, decode_actor, decode_advisory_projection, decode_mutation_timing, encode_actor,
    encode_filters, encode_merge_key, encode_mutation, encode_query, encode_string_change,
    encode_update, enum_name, parse_enum, unsupported_capability,
};
use crate::ticket_source_ticket::{
    decode_feedback, decode_ticket, encode_annotation, encode_attachment, encode_crop,
    encode_feedback, encode_review,
};
use crate::{PluginHost, ScopedTicketSourceRequest, TicketSourceSession};

mod grouped;

const ATTACHMENT_CHUNK_BYTES: usize = 1024 * 1024;
const ATTACHMENT_MAX_BYTES: usize = 100 * ATTACHMENT_CHUNK_BYTES;

/// The provider-neutral registry adapter for a trusted ticket-source executable.
///
/// The registry supplies the host-owned descriptor and resolves credentials before
/// opening. Provider capabilities come from the plugin itself.
pub struct RuntimeTicketProvider {
    host: Arc<PluginHost>,
    plugin_id: String,
    configuration: Arc<v1::TicketSourceConfigureRequest>,
    pinned: Option<TicketSourceSession>,
    descriptor: ProviderDescriptor,
    streams_query: bool,
    pages_by_cursor: bool,
    pages_by_keyset: bool,
    supports_summary: bool,
    supports_native_id_resolution: bool,
    supports_resolved_get: bool,
    supports_transfer_lookup: bool,
    reports_update_timing: bool,
    supports_compound_note_append: bool,
    supports_current_user_assignment: bool,
    supports_restore: bool,
    supports_purge_trashed: bool,
    supports_attachment_read: bool,
    supports_attachment_upload: bool,
    supports_attachment_delete_ids: bool,
    supports_attachment_markup: bool,
}

impl RuntimeTicketProvider {
    /// Configures and reads the capabilities of an already registered plugin.
    pub fn open(
        host: Arc<PluginHost>,
        plugin_id: String,
        configuration: Arc<v1::TicketSourceConfigureRequest>,
        descriptor: ProviderDescriptor,
    ) -> Result<Self, ProviderError> {
        Self::open_with_session(host, plugin_id, configuration, descriptor, false)
    }

    /// Open a server-lifetime provider without rebinding an admitted operation.
    pub fn open_shared(
        host: Arc<PluginHost>,
        plugin_id: String,
        configuration: Arc<v1::TicketSourceConfigureRequest>,
        descriptor: ProviderDescriptor,
    ) -> Result<Self, ProviderError> {
        Self::open_with_session(host, plugin_id, configuration, descriptor, true)
    }

    fn open_with_session(
        host: Arc<PluginHost>,
        plugin_id: String,
        configuration: Arc<v1::TicketSourceConfigureRequest>,
        descriptor: ProviderDescriptor,
        shared: bool,
    ) -> Result<Self, ProviderError> {
        let mut provider = Self {
            host,
            plugin_id,
            configuration,
            pinned: None,
            descriptor,
            streams_query: false,
            pages_by_cursor: false,
            pages_by_keyset: false,
            supports_summary: false,
            supports_native_id_resolution: false,
            supports_resolved_get: false,
            supports_transfer_lookup: false,
            reports_update_timing: false,
            supports_compound_note_append: false,
            supports_current_user_assignment: false,
            supports_restore: false,
            supports_purge_trashed: false,
            supports_attachment_read: false,
            supports_attachment_upload: false,
            supports_attachment_delete_ids: false,
            supports_attachment_markup: false,
        };
        if provider.descriptor.connection_id != provider.configuration.connection_id {
            return Err(provider.error(
                "",
                "configure",
                PluginError::invalid_argument(
                    "ticket source configuration and registry scope differ",
                ),
            ));
        }
        if shared {
            provider.pinned = Some(
                provider
                    .host
                    .configure_shared_ticket_source(
                        &provider.plugin_id,
                        provider.configuration.clone(),
                    )
                    .map_err(|error| provider.error("", "configure", error))?,
            );
        }
        let reply = provider.call(
            &method::DESCRIBE,
            &v1::TicketSourceDescribeRequest {
                connection_id: provider.connection_id().to_owned(),
            },
            "",
            "describe",
        )?;
        if reply.connection_id != provider.connection_id() {
            return Err(provider.error(
                "",
                "describe",
                PluginError::invalid_argument("ticket source replied with a different connection"),
            ));
        }
        provider.streams_query = reply
            .features
            .iter()
            .any(|feature| feature == QUERY_STREAM_FEATURE);
        provider.pages_by_cursor = reply
            .features
            .iter()
            .any(|feature| feature == QUERY_PAGE_FEATURE);
        provider.pages_by_keyset = reply
            .features
            .iter()
            .any(|feature| feature == QUERY_AFTER_FEATURE);
        provider.supports_summary = reply
            .features
            .iter()
            .any(|feature| feature == SUMMARY_FEATURE);
        provider.supports_native_id_resolution = reply
            .features
            .iter()
            .any(|feature| feature == RESOLVE_NATIVE_ID_FEATURE);
        provider.supports_resolved_get = reply
            .features
            .iter()
            .any(|feature| feature == GET_RESOLVED_FEATURE);
        provider.supports_transfer_lookup = reply
            .features
            .iter()
            .any(|feature| feature == FIND_TRANSFER_FEATURE);
        provider.reports_update_timing = reply
            .features
            .iter()
            .any(|feature| feature == UPDATE_TIMING_FEATURE);
        provider.supports_compound_note_append = reply
            .features
            .iter()
            .any(|feature| feature == COMPOUND_NOTE_APPEND_FEATURE);
        provider.supports_current_user_assignment = reply
            .features
            .iter()
            .any(|feature| feature == ASSIGN_CURRENT_USER_FEATURE);
        provider.supports_restore = reply
            .features
            .iter()
            .any(|feature| feature == RESTORE_FEATURE);
        provider.supports_purge_trashed = reply
            .features
            .iter()
            .any(|feature| feature == PURGE_TRASHED_FEATURE);
        provider.supports_attachment_read = reply
            .features
            .iter()
            .any(|feature| feature == ATTACHMENT_READ_FEATURE);
        provider.supports_attachment_upload = reply
            .features
            .iter()
            .any(|feature| feature == ATTACHMENT_UPLOAD_FEATURE);
        provider.supports_attachment_delete_ids = reply
            .features
            .iter()
            .any(|feature| feature == ATTACHMENT_DELETE_IDS_FEATURE);
        provider.supports_attachment_markup = reply
            .features
            .iter()
            .any(|feature| feature == ATTACHMENT_MARKUP_FEATURE);
        provider.descriptor.capabilities = capabilities(reply);
        Ok(provider)
    }

    /// A plugin built before the milestone fields would ignore them as unknown protobuf
    /// fields, so a write it has not advertised is refused here, never dropped (HS2-F8SSG1).
    fn refuse_unadvertised(&self, milestone: bool, due_on: bool) -> Result<(), ProviderError> {
        let capabilities = &self.descriptor.capabilities;
        let capability = if milestone && !capabilities.milestones {
            "milestones"
        } else if due_on && !capabilities.due_dates {
            "due_dates"
        } else {
            return Ok(());
        };
        Err(ProviderError::Unsupported {
            connection_id: self.connection_id().to_owned(),
            capability,
        })
    }

    pub fn streams_query(&self) -> bool {
        self.streams_query
    }

    pub fn pages_by_keyset(&self) -> bool {
        self.pages_by_keyset
    }

    pub fn pages_by_cursor(&self) -> bool {
        self.pages_by_cursor
    }

    pub fn supports_summary(&self) -> bool {
        self.supports_summary
    }

    pub fn supports_native_id_resolution(&self) -> bool {
        self.supports_native_id_resolution
    }

    pub fn supports_resolved_get(&self) -> bool {
        self.supports_resolved_get
    }

    pub fn supports_transfer_lookup(&self) -> bool {
        self.supports_transfer_lookup
    }

    pub fn reports_update_timing(&self) -> bool {
        self.reports_update_timing
    }

    pub fn supports_compound_note_append(&self) -> bool {
        self.supports_compound_note_append
    }

    pub fn supports_current_user_assignment(&self) -> bool {
        self.supports_current_user_assignment
    }

    pub fn supports_restore(&self) -> bool {
        self.supports_restore
    }

    pub fn supports_purge_trashed(&self) -> bool {
        self.supports_purge_trashed
    }

    pub fn supports_attachment_read(&self) -> bool {
        self.supports_attachment_read
    }

    pub fn supports_attachment_upload(&self) -> bool {
        self.supports_attachment_upload
    }

    pub fn supports_attachment_delete_ids(&self) -> bool {
        self.supports_attachment_delete_ids
    }

    pub fn supports_attachment_markup(&self) -> bool {
        self.supports_attachment_markup
    }

    fn connection_id(&self) -> &str {
        &self.descriptor.connection_id
    }

    fn session(&self) -> Result<TicketSourceSession, ProviderError> {
        if let Some(session) = &self.pinned {
            return Ok(session.clone());
        }
        self.host
            .configure_ticket_source(&self.plugin_id, self.configuration.clone())
            .map_err(|error| self.error("", "configure", error))
    }

    fn reference(&self, native_id: &str) -> v1::TicketSourceRef {
        v1::TicketSourceRef {
            connection_id: self.connection_id().to_owned(),
            native_id: native_id.to_owned(),
        }
    }

    fn call<Req, Resp>(
        &self,
        method: &UnaryMethod<Req, Resp>,
        request: &Req,
        native_id: &str,
        capability: &'static str,
    ) -> Result<Resp, ProviderError>
    where
        Req: prost::Message + Serialize + ScopedTicketSourceRequest,
        Resp: prost::Message + Default + DeserializeOwned,
    {
        self.session()?
            .call(method, request, None)
            .map_err(|error| self.error(native_id, capability, error))
    }

    fn call_ticket<Req>(
        &self,
        method: &UnaryMethod<Req, v1::TicketSourceTicket>,
        request: &Req,
        native_id: &str,
        capability: &'static str,
    ) -> Result<ApiTicket, ProviderError>
    where
        Req: prost::Message + Serialize + ScopedTicketSourceRequest,
    {
        let reply = self.call(method, request, native_id, capability)?;
        self.ticket(reply, native_id, capability)
    }

    fn ticket(
        &self,
        reply: v1::TicketSourceTicket,
        expected_native_id: &str,
        capability: &'static str,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = decode_ticket(self.connection_id(), reply)
            .map_err(|error| self.error(expected_native_id, capability, error))?;
        if !expected_native_id.is_empty() && expected_native_id != ticket.native_id {
            return Err(self.error(
                expected_native_id,
                capability,
                PluginError::invalid_argument("ticket source replied with a different native id"),
            ));
        }
        Ok(ticket)
    }

    fn download(
        &self,
        native_id: &str,
        attachment_id: &str,
        original: bool,
    ) -> Result<Vec<u8>, ProviderError> {
        let request = v1::TicketSourceGetAttachmentRequest {
            ticket: Some(self.reference(native_id)),
            attachment_id: attachment_id.to_owned(),
            original,
        };
        let map_error = |error| self.error(native_id, "attachments", error);
        let mut stream = self
            .session()?
            .stream(&method::GET_ATTACHMENT, &request, None)
            .map_err(map_error)?;
        let mut bytes = Vec::new();
        for item in &mut stream {
            let chunk = item.map_err(map_error)?;
            if chunk.offset != bytes.len() as u64
                || chunk.data.is_empty()
                || chunk.data.len() > ATTACHMENT_CHUNK_BYTES
            {
                return Err(map_error(PluginError::invalid_argument(
                    "invalid attachment chunk",
                )));
            }
            bytes.extend(chunk.data);
        }
        stream.finish().map_err(map_error)?;
        Ok(bytes)
    }

    fn attachment_mutation_error(
        &self,
        native_id: &str,
        attachment_id: &str,
        capability: &'static str,
        error: PluginError,
    ) -> ProviderError {
        if error.code != code::INVALID_NATIVE_ID {
            return self.error(native_id, capability, error);
        }
        let id = match error.message.as_str() {
            ATTACHMENT_ID_FIELD => attachment_id,
            TICKET_ID_FIELD => native_id,
            _ => {
                return self.error(
                    native_id,
                    capability,
                    PluginError::invalid_argument("invalid native ID error reply"),
                );
            }
        };
        self.invalid_native_id(id)
    }

    fn invalid_native_id(&self, id: &str) -> ProviderError {
        let provider = match self.descriptor.provider_kind() {
            kind @ (ProviderKind::GitHub | ProviderKind::GitLab | ProviderKind::Jira) => {
                kind.as_str()
            }
            ProviderKind::Git | ProviderKind::Other => "ticket source",
        };
        ProviderError::InvalidNativeId {
            provider,
            id: id.into(),
        }
    }

    fn error(
        &self,
        native_id: &str,
        capability: &'static str,
        error: PluginError,
    ) -> ProviderError {
        let connection_id = self.connection_id().to_owned();
        match error.code.as_str() {
            code::NOT_FOUND => {
                if native_id.is_empty() {
                    ProviderError::UnknownConnection(connection_id)
                } else {
                    ProviderError::NotFound {
                        connection_id,
                        native_id: native_id.into(),
                    }
                }
            }
            code::UNSUPPORTED => ProviderError::Unsupported {
                connection_id,
                capability: unsupported_capability(&error.capability, capability),
            },
            code::AUTHENTICATION => ProviderError::Authentication {
                connection_id,
                message: error.message,
            },
            code::CONFLICT => ProviderError::Conflict {
                ticket: if error.stale && !native_id.is_empty() {
                    format!("{connection_id}:{native_id}")
                } else {
                    native_id.into()
                },
                message: if error.stale {
                    ISSUE_CHANGED_SINCE_READ.into()
                } else {
                    error.message
                },
            },
            code::RATE_LIMITED => ProviderError::RateLimited {
                connection_id,
                retry_after_seconds: error.retry_after_seconds,
            },
            code::NOT_IN_TRASH => match parse_enum("trash status", error.message) {
                Ok(status) => OpError::NotInTrash(status).into(),
                Err(error) => {
                    StoreError::Io(io::Error::new(ErrorKind::InvalidData, error.message)).into()
                }
            },
            code::DEADLINE_EXCEEDED => {
                StoreError::Io(io::Error::new(ErrorKind::TimedOut, error.message)).into()
            }
            code::UNAVAILABLE => ProviderError::Unavailable {
                connection_id,
                message: error.message,
                retry_after_seconds: error.retry_after_seconds,
            },
            code::INVALID_ARGUMENT => {
                StoreError::Io(io::Error::new(ErrorKind::InvalidInput, error.message)).into()
            }
            code::INVALID_NATIVE_ID
                if matches!(capability, RESOLVE_NATIVE_ID_FEATURE | GET_RESOLVED_FEATURE)
                    && error.message == TICKET_ID_FIELD =>
            {
                self.invalid_native_id(native_id)
            }
            _ => StoreError::Io(io::Error::other(error.message)).into(),
        }
    }
}

impl TicketProvider for RuntimeTicketProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        self.descriptor.clone()
    }

    fn query(&self, query: &TicketQuery) -> Result<Vec<ApiTicket>, ProviderError> {
        let request = encode_query(self.connection_id(), query)
            .map_err(|error| self.error("", "query", error))?;
        if self.streams_query {
            let map_error = |error| self.error("", "query", error);
            let mut stream = self
                .session()?
                .stream(
                    &method::QUERY_STREAM,
                    &request,
                    Some(self.host.config().default_deadline),
                )
                .map_err(map_error)?;
            let mut tickets = Vec::new();
            for item in &mut stream {
                let item = item.map_err(map_error)?;
                if query.limit.is_some_and(|limit| tickets.len() >= limit) {
                    return Err(map_error(PluginError::invalid_argument(
                        "ticket-source collection exceeds the requested row limit",
                    )));
                }
                tickets.push(self.ticket(item, "", "query")?);
            }
            stream.finish().map_err(map_error)?;
            return Ok(tickets);
        }
        let reply = self.call(&method::QUERY, &request, "", "query")?;
        reply
            .tickets
            .into_iter()
            .map(|ticket| self.ticket(ticket, "", "query"))
            .collect()
    }

    fn query_page(
        &self,
        query: &TicketQuery,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ProviderTicketPage, ProviderError> {
        let map_error = |error| self.error("", "query", error);
        let request = v1::TicketSourceQueryPageRequest {
            connection_id: self.connection_id().to_owned(),
            filters: Some(encode_filters(query).map_err(map_error)?),
            cursor: cursor.map(Into::into),
            limit: u32::try_from(limit)
                .map_err(|_| map_error(PluginError::invalid_argument("invalid page limit")))?,
        };
        let reply = self.call(&method::QUERY_PAGE, &request, "", "query")?;
        if reply.tickets.len() > limit {
            return Err(map_error(PluginError::invalid_argument(
                "ticket source page exceeded its requested limit",
            )));
        }
        Ok(ProviderTicketPage {
            next_cursor: reply.next_cursor,
            items: reply
                .tickets
                .into_iter()
                .map(|ticket| self.ticket(ticket, "", "query"))
                .collect::<Result<_, _>>()?,
        })
    }

    fn query_after(
        &self,
        query: &TicketQuery,
        after: Option<&MergeKey>,
        resume: Option<&str>,
        limit: usize,
    ) -> Result<ProviderKeysetPage, ProviderError> {
        let map_error = |error| self.error("", "query", error);
        let request = v1::TicketSourceQueryAfterRequest {
            connection_id: self.connection_id().to_owned(),
            filters: Some(encode_filters(query).map_err(map_error)?),
            after: after.map(encode_merge_key).transpose().map_err(map_error)?,
            resume: resume.map(Into::into),
            limit: u32::try_from(limit)
                .map_err(|_| map_error(PluginError::invalid_argument("invalid keyset limit")))?,
        };
        let reply = self.call(&method::QUERY_AFTER, &request, "", "query")?;
        if reply.items.len() > limit {
            return Err(map_error(PluginError::invalid_argument(
                "keyset page exceeded its requested limit",
            )));
        }
        Ok(ProviderKeysetPage {
            exhausted: reply.exhausted,
            items: reply
                .items
                .into_iter()
                .map(|item| {
                    Ok(ProviderKeysetItem {
                        ticket: self.ticket(
                            item.ticket.ok_or_else(|| {
                                map_error(PluginError::invalid_argument(
                                    "missing keyset item ticket",
                                ))
                            })?,
                            "",
                            "query",
                        )?,
                        resume: item.resume,
                    })
                })
                .collect::<Result<_, ProviderError>>()?,
        })
    }

    fn summary(
        &self,
        now: &str,
        day_starts: &[String],
    ) -> Result<ProviderTicketSummary, ProviderError> {
        let reply = self.call(
            &method::SUMMARY,
            &v1::TicketSourceSummaryRequest {
                connection_id: self.connection_id().to_owned(),
                now: now.into(),
                day_starts: day_starts.to_vec(),
            },
            "",
            "summary",
        )?;
        Ok(ProviderTicketSummary {
            total: reply.total,
            queued: reply.queued,
            backlog: reply.backlog,
            archive: reply.archive,
            trash: reply.trash,
            open: reply.open,
            up_next: reply.up_next,
            active: reply.active,
            started: reply.started,
            verified: reply.verified,
            completed_today: reply.completed_today,
            completion_trend: reply.completion_trend,
            remote_active: reply.remote_active,
        })
    }

    fn find_transfer(&self, operation_id: &str) -> Result<Option<ApiTicket>, ProviderError> {
        let result = self.call(
            &method::FIND_TRANSFER,
            &v1::TicketSourceFindTransferRequest {
                connection_id: self.connection_id().to_owned(),
                operation_id: operation_id.into(),
            },
            "",
            "transfer provenance",
        )?;
        result
            .ticket
            .map(|ticket| self.ticket(ticket, "", "transfer provenance"))
            .transpose()
    }

    fn get(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        self.call_ticket(&method::GET, &self.reference(native_id), native_id, "get")
    }

    fn get_detail(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        let capability = GET_RESOLVED_FEATURE;
        if !self.supports_resolved_get() {
            return Err(self.error(native_id, capability, PluginError::unsupported(capability)));
        }
        let reply = self.call(
            &method::GET_RESOLVED,
            &self.reference(native_id),
            native_id,
            capability,
        )?;
        let ticket = decode_ticket(self.connection_id(), reply)
            .map_err(|error| self.error(native_id, capability, error))?;
        validate_resolved_ticket_detail(
            self.connection_id(),
            &self.descriptor.provider,
            native_id,
            &ticket,
        )?;
        Ok(ticket)
    }

    fn get_transfer_source(&self, native_id: &str) -> Result<(ApiTicket, String), ProviderError> {
        let ticket = self.get_detail(native_id)?;
        let canonical_id = ticket.native_id.clone();
        Ok((ticket, canonical_id))
    }

    fn resolve_native_id(&self, native_id: &str) -> Result<String, ProviderError> {
        let capability = RESOLVE_NATIVE_ID_FEATURE;
        if !self.supports_native_id_resolution() {
            return Err(self.error(native_id, capability, PluginError::unsupported(capability)));
        }
        let reply = self.call(
            &method::RESOLVE_NATIVE_ID,
            &self.reference(native_id),
            native_id,
            capability,
        )?;
        if reply.connection_id != self.connection_id() || reply.native_id.trim().is_empty() {
            return Err(self.error(
                native_id,
                capability,
                PluginError::invalid_argument(
                    "ticket source replied with an invalid canonical ticket reference",
                ),
            ));
        }
        Ok(reply.native_id)
    }

    fn create(
        &self,
        ctx: MutationContext,
        draft: ProviderDraft,
    ) -> Result<ApiTicket, ProviderError> {
        self.refuse_unadvertised(draft.milestone.is_some(), draft.due_on.is_some())?;
        let map_error = |error| self.error("", "create", error);
        let request = v1::TicketSourceCreateRequest {
            connection_id: self.connection_id().to_owned(),
            mutation: Some(encode_mutation(ctx)),
            title: draft.title,
            category: draft.category,
            priority: enum_name(draft.priority).map_err(map_error)?,
            status: enum_name(draft.status).map_err(map_error)?,
            details: draft.details,
            tags: draft.tags,
            up_next: draft.up_next,
            blocked_by: draft.blocked_by,
            transfer: draft.transfer.map(|value| v1::TicketSourceTransfer {
                operation_id: value.operation_id,
                source: Some(v1::TicketSourceRef {
                    connection_id: value.source.connection_id,
                    native_id: value.source.native_id,
                }),
            }),
            created_by: draft
                .created_by
                .as_ref()
                .map(encode_actor)
                .transpose()
                .map_err(map_error)?,
            group: draft.group,
            milestone: draft.milestone,
            due_on: draft.due_on,
        };
        self.call_ticket(&method::CREATE, &request, "", "create")
    }

    fn update(
        &self,
        native_id: &str,
        now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<ApiTicket, ProviderError> {
        self.refuse_unadvertised(patch.milestone.is_some(), patch.due_on.is_some())?;
        let request = encode_update(self.reference(native_id), &now, &patch)
            .map_err(|error| self.error(native_id, "update", error))?;
        self.call_ticket(&method::UPDATE, &request, native_id, "update")
    }

    fn update_resolved(
        &self,
        native_id: &str,
        now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<ApiTicket, ProviderError> {
        let resolved = self.resolve_native_id(native_id)?;
        if !canonical_native_id_matches(&self.descriptor.provider, native_id, &resolved) {
            return Err(ProviderError::Conflict {
                ticket: native_id.into(),
                message: "provider returned an unrelated native id".into(),
            });
        }
        self.update(&resolved, now, patch)
    }

    fn update_timed(
        &self,
        native_id: &str,
        now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<(ApiTicket, ProviderMutationTiming), ProviderError> {
        if !self.reports_update_timing {
            return self
                .update(native_id, now, patch)
                .map(|ticket| (ticket, ProviderMutationTiming::default()));
        }
        self.refuse_unadvertised(patch.milestone.is_some(), patch.due_on.is_some())?;
        let map_error = |error| self.error(native_id, "update", error);
        let request = encode_update(self.reference(native_id), &now, &patch).map_err(map_error)?;
        let reply = self.call(&method::UPDATE_TIMED, &request, native_id, "update")?;
        let ticket = reply.ticket.ok_or_else(|| {
            map_error(PluginError::invalid_argument(
                "timed update omitted its ticket",
            ))
        })?;
        let timing = reply.timing.ok_or_else(|| {
            map_error(PluginError::invalid_argument(
                "timed update omitted its timing",
            ))
        })?;
        Ok((
            self.ticket(ticket, native_id, "update")?,
            decode_mutation_timing(timing),
        ))
    }

    fn add_note(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        self.add_note_with_metadata(native_id, ctx, kind, NoteMetadataInput::default(), text)
    }

    fn add_note_with_summary(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        summary: Option<String>,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        self.add_note_with_metadata(
            native_id,
            ctx,
            kind,
            NoteMetadataInput {
                summary,
                ..Default::default()
            },
            text,
        )
    }

    fn add_note_with_metadata(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        input: NoteMetadataInput,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        let map_error = |error| self.error(native_id, "notes", error);
        let request = v1::TicketSourceAddNoteRequest {
            ticket: Some(self.reference(native_id)),
            mutation: Some(encode_mutation(ctx)),
            kind: enum_name(kind).map_err(map_error)?,
            text,
            kind_explicit: input.kind_explicit,
            summary: input.summary,
            confidence: input.confidence.map(|value| u32::from(value.get())),
            actor: input
                .actor
                .as_ref()
                .map(encode_actor)
                .transpose()
                .map_err(map_error)?,
            ai_feedback: input
                .ai_feedback
                .map(encode_feedback)
                .transpose()
                .map_err(map_error)?,
            human_edited: input.human_edited,
            response_to: input.response_to,
        };
        self.call_ticket(&method::ADD_NOTE, &request, native_id, "notes")
    }

    fn edit_note(
        &self,
        native_id: &str,
        note_id: &str,
        now: Timestamp,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        self.edit_note_with_metadata(
            native_id,
            note_id,
            now,
            NoteEditInput {
                text: Some(text),
                ..Default::default()
            },
        )
    }

    fn edit_note_with_metadata(
        &self,
        native_id: &str,
        note_id: &str,
        now: Timestamp,
        input: NoteEditInput,
    ) -> Result<ApiTicket, ProviderError> {
        use v1::ticket_source_confidence_change::Change;
        let map_error = |error| self.error(native_id, "note_edit", error);
        let request = v1::TicketSourceEditNoteRequest {
            note: Some(v1::TicketSourceNoteRequest {
                ticket: Some(self.reference(native_id)),
                note_id: note_id.into(),
                now: now.to_string(),
            }),
            kind: input.kind.map(enum_name).transpose().map_err(map_error)?,
            text: input.text,
            summary: encode_string_change(input.summary),
            confidence: input
                .confidence
                .map(|change| v1::TicketSourceConfidenceChange {
                    change: Some(match change {
                        Some(value) => Change::Set(u32::from(value.get())),
                        None => Change::Clear(v1::Empty {}),
                    }),
                }),
            actor: input
                .actor
                .as_ref()
                .map(encode_actor)
                .transpose()
                .map_err(map_error)?,
            allow_feedback_prompt_edit: input.allow_feedback_prompt_edit,
            response_to: encode_string_change(input.response_to),
        };
        self.call_ticket(&method::EDIT_NOTE, &request, native_id, "note_edit")
    }

    fn delete_note(
        &self,
        native_id: &str,
        note_id: &str,
        now: Timestamp,
    ) -> Result<ApiTicket, ProviderError> {
        self.call_ticket(
            &method::DELETE_NOTE,
            &v1::TicketSourceNoteRequest {
                ticket: Some(self.reference(native_id)),
                note_id: note_id.into(),
                now: now.to_string(),
            },
            native_id,
            "note_delete",
        )
    }

    fn attachment_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        self.download(native_id, attachment_id, false)
    }

    fn attachment_original_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        self.download(native_id, attachment_id, true)
    }

    fn add_attachment(
        &self,
        native_id: &str,
        attachment: ApiAttachment,
        bytes: Vec<u8>,
    ) -> Result<ApiTicket, ProviderError> {
        let map_error = |error| self.error(native_id, "attachments", error);
        if bytes.len() > ATTACHMENT_MAX_BYTES {
            return Err(map_error(PluginError::invalid_argument(
                "attachment exceeds the upload limit",
            )));
        }
        let session = self.session()?;
        let request = v1::TicketSourceBeginAttachmentUploadRequest {
            ticket: Some(self.reference(native_id)),
            attachment: Some(encode_attachment(attachment).map_err(map_error)?),
            size_bytes: bytes.len() as u64,
        };
        let upload = session
            .call(&method::BEGIN_ATTACHMENT_UPLOAD, &request, None)
            .map_err(map_error)?;
        if upload.connection_id != self.connection_id() || upload.upload_id.is_empty() {
            return Err(map_error(PluginError::invalid_argument(
                "invalid attachment upload reply",
            )));
        }
        for (index, bytes) in bytes.chunks(ATTACHMENT_CHUNK_BYTES).enumerate() {
            let request = v1::TicketSourceUploadChunkRequest {
                upload: Some(upload.clone()),
                chunk: Some(v1::TicketSourceChunk {
                    offset: (index * ATTACHMENT_CHUNK_BYTES) as u64,
                    data: bytes.to_vec(),
                }),
            };
            session
                .call(&method::UPLOAD_CHUNK, &request, None)
                .map_err(map_error)?;
        }
        let reply = session
            .call(&method::COMMIT_ATTACHMENT_UPLOAD, &upload, None)
            .map_err(map_error)?;
        self.ticket(reply, native_id, "attachments")
    }

    fn set_attachment_markup(
        &self,
        native_id: &str,
        attachment_id: &str,
        expected_revision: Option<&str>,
        markup: AttachmentMarkup,
    ) -> Result<ApiTicket, ProviderError> {
        let annotations = markup
            .annotations
            .into_iter()
            .map(encode_annotation)
            .collect::<Result<_, _>>()
            .map_err(|error| self.error(native_id, "attachment_crop", error))?;
        let request = v1::TicketSourceSetAttachmentMarkupRequest {
            ticket: Some(self.reference(native_id)),
            attachment_id: attachment_id.into(),
            expected_revision: expected_revision.map(Into::into),
            annotations,
            crop: markup.crop.map(encode_crop),
        };
        let reply = self
            .session()?
            .call(&method::SET_ATTACHMENT_MARKUP, &request, None)
            .map_err(|error| match error.code.as_str() {
                code::NOT_FOUND if error.message == ATTACHMENT_ID_FIELD => {
                    self.error(attachment_id, "attachment_crop", error)
                }
                code::CONFLICT if !error.stale => ProviderError::Conflict {
                    ticket: format!("{}:{native_id}", self.connection_id()),
                    message: error.message,
                },
                _ => self.attachment_mutation_error(
                    native_id,
                    attachment_id,
                    "attachment_crop",
                    error,
                ),
            })?;
        self.ticket(reply, native_id, "attachment_crop")
    }

    fn delete_attachment(
        &self,
        native_id: &str,
        attachment_id: &str,
        now: Timestamp,
    ) -> Result<ApiTicket, ProviderError> {
        let request = v1::TicketSourceDeleteAttachmentRequest {
            ticket: Some(self.reference(native_id)),
            attachment_id: attachment_id.into(),
            now: now.to_string(),
        };
        let reply = self
            .session()?
            .call(&method::DELETE_ATTACHMENT, &request, None)
            .map_err(|error| {
                self.attachment_mutation_error(native_id, attachment_id, "attachment_delete", error)
            })?;
        self.ticket(reply, native_id, "attachment_delete")
    }

    fn close(
        &self,
        native_id: &str,
        now: Timestamp,
        reason: CloseReason,
        duplicate_of: Option<String>,
    ) -> Result<ApiTicket, ProviderError> {
        let reason = enum_name(reason).map_err(|error| self.error(native_id, "close", error))?;
        self.call_ticket(
            &method::CLOSE,
            &v1::TicketSourceCloseRequest {
                ticket: Some(self.reference(native_id)),
                now: now.to_string(),
                reason,
                duplicate_of,
            },
            native_id,
            "close",
        )
    }

    fn assign(
        &self,
        native_id: &str,
        now: Timestamp,
        assignees: Option<Vec<String>>,
        reviews: Vec<ReviewRequest>,
    ) -> Result<ApiTicket, ProviderError> {
        let reviews = reviews
            .into_iter()
            .map(encode_review)
            .collect::<Result<_, _>>()
            .map_err(|error| self.error(native_id, "assignment", error))?;
        self.call_ticket(
            &method::ASSIGN,
            &v1::TicketSourceAssignRequest {
                ticket: Some(self.reference(native_id)),
                now: now.to_string(),
                assignees: assignees.map(|values| v1::TicketSourceStrings { values }),
                reviews,
            },
            native_id,
            "assignment",
        )
    }

    fn claim_next(
        &self,
        now: Timestamp,
        lease_expires: Timestamp,
        worker: &str,
        label: Option<String>,
    ) -> Result<Option<ApiTicket>, ProviderError> {
        let reply = self.call(
            &method::CLAIM_NEXT,
            &v1::TicketSourceClaimNextRequest {
                connection_id: self.connection_id().to_owned(),
                now: now.to_string(),
                lease_expires: lease_expires.to_string(),
                worker: worker.into(),
                label,
            },
            "",
            "claims",
        )?;
        reply
            .ticket
            .map(|ticket| self.ticket(ticket, "", "claims"))
            .transpose()
    }

    fn release(
        &self,
        native_id: &str,
        now: Timestamp,
        worker: &str,
        force: bool,
    ) -> Result<ApiTicket, ProviderError> {
        self.call_ticket(
            &method::RELEASE,
            &v1::TicketSourceReleaseRequest {
                ticket: Some(self.reference(native_id)),
                now: now.to_string(),
                worker: worker.into(),
                force,
            },
            native_id,
            "claims",
        )
    }

    fn renew(
        &self,
        native_id: &str,
        now: Timestamp,
        lease_expires: Timestamp,
        worker: &str,
    ) -> Result<ApiTicket, ProviderError> {
        self.call_ticket(
            &method::RENEW,
            &v1::TicketSourceRenewRequest {
                ticket: Some(self.reference(native_id)),
                now: now.to_string(),
                lease_expires: lease_expires.to_string(),
                worker: worker.into(),
            },
            native_id,
            "claims",
        )
    }

    fn restore(&self, native_id: &str, now: Timestamp) -> Result<ApiTicket, ProviderError> {
        self.call_ticket(
            &method::RESTORE,
            &v1::TicketSourceTimedTicketRequest {
                ticket: Some(self.reference(native_id)),
                now: now.to_string(),
            },
            native_id,
            "trash_restore",
        )
    }

    fn purge_trashed(&self, native_id: &str) -> Result<ProviderPurgeOutcome, ProviderError> {
        use v1::ticket_source_purge_outcome::Outcome;
        let reply = self.call(
            &method::PURGE_TRASHED,
            &self.reference(native_id),
            native_id,
            "permanent_delete",
        )?;
        match reply.outcome {
            Some(Outcome::Purged(_)) => Ok(ProviderPurgeOutcome::Purged),
            Some(Outcome::RetainedReason(message)) => {
                Ok(ProviderPurgeOutcome::Retained { message })
            }
            None => Err(self.error(
                native_id,
                "permanent_delete",
                PluginError::invalid_argument("missing purge result"),
            )),
        }
    }

    fn advisory_claims(
        &self,
        native_id: &str,
        now_unix_ms: i64,
        skew_allowance_ms: i64,
    ) -> Result<AdvisoryClaimProjection, ProviderError> {
        let request = v1::TicketSourceAdvisoryClaimsRequest {
            ticket: Some(self.reference(native_id)),
            now_unix_ms,
            skew_allowance_ms,
        };
        let reply = self.call(
            &method::ADVISORY_CLAIMS,
            &request,
            native_id,
            "advisory_claims",
        )?;
        decode_advisory_projection(reply)
            .map_err(|error| self.error(native_id, "advisory_claims", error))
    }

    fn append_advisory_claim_event(
        &self,
        native_id: &str,
        event: &AdvisoryClaimEvent,
        now_unix_ms: i64,
        skew_allowance_ms: i64,
    ) -> Result<AdvisoryClaimProjection, ProviderError> {
        use v1::ticket_source_append_advisory_claim_event_request::Event;
        let map_error = |error| self.error(native_id, "advisory_claims", error);
        if event.ticket.connection_id != self.connection_id()
            || event.ticket.native_id != native_id
            || event.provider_order != 0
        {
            return Err(map_error(PluginError::invalid_argument(
                "invalid advisory claim scope or order",
            )));
        }
        let kind = match &event.kind {
            AdvisoryClaimEventKind::Claim { expires_unix_ms } => {
                Event::ClaimExpiresUnixMs(*expires_unix_ms)
            }
            AdvisoryClaimEventKind::Renew { expires_unix_ms } => {
                Event::RenewExpiresUnixMs(*expires_unix_ms)
            }
            AdvisoryClaimEventKind::Release => Event::Release(v1::Empty {}),
        };
        let request = v1::TicketSourceAppendAdvisoryClaimEventRequest {
            scope: Some(v1::TicketSourceAdvisoryClaimsRequest {
                ticket: Some(self.reference(native_id)),
                now_unix_ms,
                skew_allowance_ms,
            }),
            worker: event.worker.clone(),
            operation_id: event.operation_id.clone(),
            event: Some(kind),
        };
        let reply = self.call(
            &method::APPEND_ADVISORY_CLAIM_EVENT,
            &request,
            native_id,
            "advisory_claims",
        )?;
        decode_advisory_projection(reply).map_err(map_error)
    }

    fn ai_feedback_records(&self) -> Result<Vec<AiFeedbackRecord>, ProviderError> {
        let reply = self.call(
            &method::AI_FEEDBACK_RECORDS,
            &v1::TicketSourceDescribeRequest {
                connection_id: self.connection_id().to_owned(),
            },
            "",
            "ai_feedback",
        )?;
        reply
            .records
            .into_iter()
            .map(|record| {
                let map_error = |error| self.error("", "ai_feedback", error);
                let id = record.ticket.ok_or_else(|| {
                    map_error(PluginError::invalid_argument(
                        "missing feedback ticket identity",
                    ))
                })?;
                if id.connection_id != self.connection_id() || id.native_id.is_empty() {
                    return Err(map_error(PluginError::invalid_argument(
                        "invalid feedback ticket scope",
                    )));
                }
                let feedback = record
                    .feedback
                    .ok_or_else(|| map_error(PluginError::invalid_argument("missing feedback")))?;
                let feedback = decode_feedback(feedback).map_err(map_error)?;
                let rater = record
                    .rater
                    .map(decode_actor)
                    .transpose()
                    .map_err(map_error)?;
                Ok(AiFeedbackRecord {
                    connection_id: id.connection_id,
                    ticket_id: id.native_id,
                    slug: record.slug,
                    note_id: record.note_id,
                    target: feedback.target,
                    rating: feedback.rating,
                    explanation: feedback.explanation,
                    rater,
                    created_at: record.created_at,
                    edited_at: record.edited_at,
                    legacy: record.legacy,
                })
            })
            .collect()
    }

    fn rate_ai_content(
        &self,
        native_id: &str,
        now: Timestamp,
        feedback: AiFeedback,
        actor: NoteActor,
        expected_token: Option<&str>,
    ) -> Result<ApiTicket, ProviderError> {
        let map_error = |error| self.error(native_id, "ai_feedback", error);
        self.call_ticket(
            &method::RATE_AI_CONTENT,
            &v1::TicketSourceRateAiContentRequest {
                ticket: Some(self.reference(native_id)),
                now: now.to_string(),
                feedback: Some(encode_feedback(feedback).map_err(map_error)?),
                actor: Some(encode_actor(&actor).map_err(map_error)?),
                expected_token: expected_token.map(Into::into),
            },
            native_id,
            "ai_feedback",
        )
    }

    fn group_directory(&self) -> Result<hotsheet_ticketing::groups::GroupDirectory, ProviderError> {
        self.plugin_group_directory()
    }

    fn set_group_of_members(
        &self,
        directory: &hotsheet_ticketing::groups::GroupDirectory,
        from_key: &str,
        to: Option<&str>,
        message: &str,
    ) -> Result<hotsheet_ticketing::groups::GroupWrite, ProviderError> {
        self.plugin_set_group_of_members(directory, from_key, to, message)
    }

    fn report_not_working(
        &self,
        native_id: &str,
        now: Timestamp,
        report: hotsheet_ticketing::NotWorkingReport,
    ) -> Result<ApiTicket, ProviderError> {
        self.plugin_report_not_working(native_id, now, report)
    }

    fn assign_current_user(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        self.call_ticket(
            &method::ASSIGN_CURRENT_USER,
            &self.reference(native_id),
            native_id,
            "assign_current_user",
        )
    }
}
