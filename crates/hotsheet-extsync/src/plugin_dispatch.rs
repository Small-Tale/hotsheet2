//! First-party ticket-source RPCs over the runtime plugin transport (HS2-PJQ0MQ).

mod groups;
mod mutations;
mod uploads;
mod verification;

use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::{Arc, RwLock};

use hotsheet_plugin_host::ticket_source_mapping::{decode_filters, decode_merge_key, decode_query};
use hotsheet_plugin_host::ticket_source_ticket::encode_ticket;
use hotsheet_plugin_protocol::serve::{CallContext, Handler, ServeOptions, serve};
use hotsheet_plugin_protocol::ticket_source::{
    ASSIGN_CURRENT_USER_FEATURE, ATTACHMENT_DELETE_IDS_FEATURE, ATTACHMENT_MARKUP_FEATURE,
    ATTACHMENT_READ_FEATURE, ATTACHMENT_UPLOAD_FEATURE, CAPABILITY, COMPOUND_NOTE_APPEND_FEATURE,
    FIND_TRANSFER_FEATURE, GET_RESOLVED_FEATURE, PURGE_TRASHED_FEATURE, QUERY_AFTER_FEATURE,
    QUERY_PAGE_FEATURE, QUERY_STREAM_FEATURE, RESOLVE_NATIVE_ID_FEATURE, RESTORE_FEATURE,
    SUMMARY_FEATURE, TICKET_ID_FIELD, UPDATE_TIMING_FEATURE, method,
};
use hotsheet_plugin_protocol::{Payload, PluginError, Transport, code, v1};
use hotsheet_ticketing::provider::INVALID_NOTE_RESPONSE_TARGET;
use hotsheet_ticketing::wire::ApiTicket;
use hotsheet_ticketing::{
    OpError, ProviderCapabilities, ProviderConnection, ProviderError, TicketProvider,
};
use serde_json::Value;

type SharedProvider = Arc<dyn TicketProvider>;
type Factory =
    dyn Fn(v1::TicketSourceConfigureRequest) -> Result<SharedProvider, PluginError> + Send + Sync;

/// One process may host several independently configured connections.
pub struct TicketSourceDispatcher {
    factory: Box<Factory>,
    providers: RwLock<HashMap<String, SharedProvider>>,
    uploads: uploads::Uploads,
}

impl TicketSourceDispatcher {
    /// Inject the provider constructor. It must build a complete provider before returning.
    pub fn new(
        factory: impl Fn(v1::TicketSourceConfigureRequest) -> Result<SharedProvider, PluginError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            factory: Box::new(factory),
            providers: RwLock::default(),
            uploads: uploads::Uploads::default(),
        }
    }

    fn configure(
        &self,
        request: v1::TicketSourceConfigureRequest,
    ) -> Result<v1::Empty, PluginError> {
        if request.connection_id.trim().is_empty() {
            return Err(PluginError::invalid_argument("connection ID is required"));
        }
        let id = request.connection_id.clone();
        let replacement = (self.factory)(request)?;
        if replacement.descriptor().connection_id != id {
            return Err(PluginError::invalid_argument(
                "provider connection scope mismatch",
            ));
        }
        let previous = self
            .providers
            .write()
            .map_err(|_| PluginError::internal("provider binding lock is unavailable"))?
            .insert(id, replacement);
        // Drop the old credential-bearing instance after unlocking. In-flight reads keep
        // the provider they acquired, and a failed Configure leaves the old binding live.
        drop(previous);
        Ok(v1::Empty {})
    }

    fn provider(&self, id: &str) -> Result<SharedProvider, PluginError> {
        self.providers
            .read()
            .map_err(|_| PluginError::internal("provider binding lock is unavailable"))?
            .get(id)
            .cloned()
            .ok_or_else(|| PluginError::new(code::NOT_FOUND, "connection is not configured"))
    }

    fn describe(
        &self,
        request: v1::TicketSourceDescribeRequest,
    ) -> Result<v1::TicketSourceDescription, PluginError> {
        let descriptor = self.provider(&request.connection_id)?.descriptor();
        let mut features = supported_features(&descriptor.capabilities);
        features.push(QUERY_STREAM_FEATURE.into());
        features.push(QUERY_PAGE_FEATURE.into());
        features.push(QUERY_AFTER_FEATURE.into());
        features.push(SUMMARY_FEATURE.into());
        features.push(RESOLVE_NATIVE_ID_FEATURE.into());
        features.push(GET_RESOLVED_FEATURE.into());
        features.push(FIND_TRANSFER_FEATURE.into());
        features.push(ASSIGN_CURRENT_USER_FEATURE.into());
        features.push(RESTORE_FEATURE.into());
        features.push(PURGE_TRASHED_FEATURE.into());
        if descriptor.capabilities.attachments {
            features.push(ATTACHMENT_READ_FEATURE.into());
            features.push(ATTACHMENT_UPLOAD_FEATURE.into());
        }
        if descriptor.capabilities.attachment_delete {
            features.push(ATTACHMENT_DELETE_IDS_FEATURE.into());
        }
        if descriptor.capabilities.attachment_crop {
            features.push(ATTACHMENT_MARKUP_FEATURE.into());
        }
        if descriptor.capabilities.update {
            features.push(UPDATE_TIMING_FEATURE.into());
            if descriptor.capabilities.notes {
                features.push(COMPOUND_NOTE_APPEND_FEATURE.into());
            }
        }
        Ok(v1::TicketSourceDescription {
            connection_id: request.connection_id,
            features,
            query_fields: descriptor.capabilities.query_fields,
        })
    }

    fn parse_native_id(
        &self,
        request: v1::TicketSourceParseNativeIdRequest,
    ) -> Result<v1::TicketSourceRef, PluginError> {
        let descriptor = self.provider(&request.connection_id)?.descriptor();
        let native_id =
            crate::unqualified_native_id(&descriptor.provider, &descriptor.locator, &request.input)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    PluginError::invalid_argument("ticket reference does not name this source")
                })?;
        Ok(v1::TicketSourceRef {
            connection_id: request.connection_id,
            native_id,
        })
    }

    fn query(
        &self,
        request: v1::TicketSourceQueryRequest,
    ) -> Result<v1::TicketSourceTickets, PluginError> {
        let id = request.connection_id.clone();
        let provider = self.provider(&id)?;
        let tickets = provider
            .query(&decode_query(request)?)
            .map_err(provider_error)?;
        Ok(v1::TicketSourceTickets {
            tickets: encode_tickets(&id, tickets)?,
        })
    }

    fn query_page(
        &self,
        request: v1::TicketSourceQueryPageRequest,
    ) -> Result<v1::TicketSourcePage, PluginError> {
        let id = &request.connection_id;
        let provider = self.provider(id)?;
        let query = request
            .filters
            .map(decode_filters)
            .transpose()?
            .unwrap_or_default();
        let page = provider
            .query_page(&query, request.cursor.as_deref(), request.limit as usize)
            .map_err(provider_error)?;
        Ok(v1::TicketSourcePage {
            tickets: encode_tickets(id, page.items)?,
            next_cursor: page.next_cursor,
        })
    }

    fn query_after(
        &self,
        request: v1::TicketSourceQueryAfterRequest,
    ) -> Result<v1::TicketSourceKeysetPage, PluginError> {
        let id = &request.connection_id;
        let provider = self.provider(id)?;
        let query = request
            .filters
            .map(decode_filters)
            .transpose()?
            .unwrap_or_default();
        let after = request.after.map(decode_merge_key).transpose()?;
        let page = provider
            .query_after(
                &query,
                after.as_ref(),
                request.resume.as_deref(),
                request.limit as usize,
            )
            .map_err(provider_error)?;
        Ok(v1::TicketSourceKeysetPage {
            items: page
                .items
                .into_iter()
                .map(|item| {
                    Ok(v1::TicketSourceKeysetItem {
                        ticket: Some(encode_scoped_ticket(id, item.ticket)?),
                        resume: item.resume,
                    })
                })
                .collect::<Result<_, PluginError>>()?,
            exhausted: page.exhausted,
        })
    }

    fn get(&self, request: v1::TicketSourceRef) -> Result<v1::TicketSourceTicket, PluginError> {
        if request.native_id.trim().is_empty() {
            return Err(PluginError::invalid_argument(
                "native ticket ID is required",
            ));
        }
        self.read_ticket(request, provider_error)
    }

    fn get_resolved(
        &self,
        request: v1::TicketSourceRef,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        if request.native_id.trim().is_empty() {
            return Err(PluginError::new(code::INVALID_NATIVE_ID, TICKET_ID_FIELD));
        }
        self.read_ticket(request, resolution_error)
    }

    fn read_ticket(
        &self,
        request: v1::TicketSourceRef,
        map_error: fn(ProviderError) -> PluginError,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let id = &request.connection_id;
        let ticket = self
            .provider(id)?
            .get(&request.native_id)
            .map_err(map_error)?;
        encode_scoped_ticket(id, ticket)
    }

    fn resolve_native_id(
        &self,
        request: v1::TicketSourceRef,
    ) -> Result<v1::TicketSourceRef, PluginError> {
        if request.native_id.trim().is_empty() {
            return Err(PluginError::new(code::INVALID_NATIVE_ID, TICKET_ID_FIELD));
        }
        let native_id = self
            .provider(&request.connection_id)?
            .resolve_native_id(&request.native_id)
            .map_err(resolution_error)?;
        Ok(v1::TicketSourceRef {
            connection_id: request.connection_id,
            native_id,
        })
    }
}

impl Handler for TicketSourceDispatcher {
    fn call(
        &self,
        name: &str,
        payload: Payload,
        context: &CallContext,
    ) -> Result<Payload, PluginError> {
        macro_rules! reply {
            ($wire:ident, $handler:ident) => {
                if name == method::$wire.name() {
                    let reply = self.$handler(method::$wire.decode_request(&payload)?)?;
                    return Ok(context.reply(&reply));
                }
            };
        }
        reply!(CONFIGURE, configure);
        reply!(DESCRIBE, describe);
        reply!(PARSE_NATIVE_ID, parse_native_id);
        reply!(QUERY, query);
        if name == method::QUERY_STREAM.name() {
            let request = method::QUERY_STREAM.decode_request(&payload)?;
            for ticket in self.query(request)?.tickets {
                if context.is_cancelled() {
                    return Err(PluginError::cancelled());
                }
                context
                    .send_item(&ticket)
                    .map_err(|_| PluginError::unavailable("ticket collection stream closed"))?;
            }
            return Ok(context.reply(&v1::Empty {}));
        }
        reply!(QUERY_PAGE, query_page);
        reply!(QUERY_AFTER, query_after);
        reply!(GET, get);
        reply!(GET_RESOLVED, get_resolved);
        reply!(RESOLVE_NATIVE_ID, resolve_native_id);
        reply!(SUMMARY, summary);
        reply!(CREATE, create);
        reply!(UPDATE, update);
        reply!(UPDATE_TIMED, update_timed);
        reply!(CLOSE, close);
        reply!(ASSIGN, assign);
        reply!(ADD_NOTE, add_note);
        reply!(EDIT_NOTE, edit_note);
        reply!(DELETE_NOTE, delete_note);
        reply!(CLAIM_NEXT, claim_next);
        reply!(RELEASE, release);
        reply!(RENEW, renew);
        reply!(ADVISORY_CLAIMS, advisory_claims);
        reply!(APPEND_ADVISORY_CLAIM_EVENT, append_advisory_claim_event);
        reply!(RESTORE, restore);
        reply!(PURGE_TRASHED, purge_trashed);
        reply!(FIND_TRANSFER, find_transfer);
        reply!(GROUP_DIRECTORY, group_directory);
        reply!(SET_GROUP_OF_MEMBERS, set_group_of_members);
        reply!(ASSIGN_CURRENT_USER, assign_current_user);
        reply!(SET_ATTACHMENT_MARKUP, set_attachment_markup);
        reply!(DELETE_ATTACHMENT, delete_attachment);
        reply!(BEGIN_ATTACHMENT_UPLOAD, begin_attachment_upload);
        reply!(UPLOAD_CHUNK, upload_chunk);
        reply!(COMMIT_ATTACHMENT_UPLOAD, commit_attachment_upload);
        if name == method::GET_ATTACHMENT.name() {
            let request = method::GET_ATTACHMENT.decode_request(&payload)?;
            let empty = self.get_attachment(request, context)?;
            return Ok(context.reply(&empty));
        }
        Err(PluginError::unsupported("ticket-source operation"))
    }
}

fn encode_tickets(
    id: &str,
    tickets: Vec<ApiTicket>,
) -> Result<Vec<v1::TicketSourceTicket>, PluginError> {
    tickets
        .into_iter()
        .map(|ticket| encode_scoped_ticket(id, ticket))
        .collect()
}

fn encode_scoped_ticket(
    id: &str,
    ticket: ApiTicket,
) -> Result<v1::TicketSourceTicket, PluginError> {
    if ticket.connection_id != id {
        return Err(PluginError::internal(
            "provider returned a ticket for a different connection",
        ));
    }
    encode_ticket(ticket)
}

fn provider_error(error: ProviderError) -> PluginError {
    // Provider errors may carry response snippets, URLs or credential settings.
    // Keep stable codes and safe diagnostics across the process boundary.
    let stale = error.is_changed_since_read();
    match error {
        ProviderError::UnknownConnection(_) | ProviderError::NotFound { .. } => PluginError::new(
            code::NOT_FOUND,
            "provider connection or ticket was not found",
        ),
        ProviderError::Unsupported { capability, .. } => PluginError::unsupported(capability),
        ProviderError::Authentication { .. } | ProviderError::Endpoint(_) => PluginError::new(
            code::AUTHENTICATION,
            "provider authorization or endpoint review is required",
        ),
        ProviderError::Conflict { message, .. } if message == INVALID_NOTE_RESPONSE_TARGET => {
            PluginError::new(code::CONFLICT, INVALID_NOTE_RESPONSE_TARGET)
        }
        ProviderError::Conflict { .. } => {
            let mut error = PluginError::new(code::CONFLICT, "provider rejected the operation");
            error.stale = stale;
            error
        }
        ProviderError::RateLimited {
            retry_after_seconds,
            ..
        } => PluginError::rate_limited(retry_after_seconds),
        ProviderError::Unavailable { .. } => {
            PluginError::unavailable("provider is temporarily unavailable")
        }
        ProviderError::Disabled { .. } => PluginError::unavailable("provider is disabled"),
        ProviderError::Operation(OpError::NotInTrash(status)) => {
            match serde_json::to_value(status) {
                Ok(Value::String(name)) => PluginError::new(code::NOT_IN_TRASH, name),
                _ => PluginError::internal("ticket status could not be encoded"),
            }
        }
        ProviderError::Store(_) | ProviderError::Operation(_) => {
            PluginError::internal("provider operation could not be completed")
        }
        ProviderError::InvalidNativeId { .. } => {
            PluginError::invalid_argument("invalid native ticket ID")
        }
    }
}

fn resolution_error(error: ProviderError) -> PluginError {
    match error {
        ProviderError::InvalidNativeId { .. } => {
            PluginError::new(code::INVALID_NATIVE_ID, TICKET_ID_FIELD)
        }
        other => provider_error(other),
    }
}

fn supported_features(caps: &ProviderCapabilities) -> Vec<String> {
    let mut features = Vec::new();
    macro_rules! include {
        ($($field:ident),+ $(,)?) => {
            $(if caps.$field { features.push(stringify!($field).into()); })+
        };
    }
    include!(
        create,
        update,
        close,
        notes,
        note_kind_edit,
        note_response_link,
        note_edit,
        note_delete,
        attachments,
        attachment_delete,
        attachment_crop,
        assignment,
        review_requests,
        dependencies,
        up_next,
        close_reasons,
        claims,
        milestones,
        due_dates,
        advisory_claims,
        note_confidence,
        offline_mutation,
        write_behind,
        history,
        provider_idempotency,
        // HS2-PQ4A2C: only a connection with `hs-group:<id>` labels turned on.
        groups,
    );
    features
}

/// The built-in provider selected by the executable entry point.
#[derive(Clone, Copy)]
pub enum FirstPartySource {
    GitHub,
    GitLab,
    Jira,
}

impl FirstPartySource {
    fn name(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GitLab => "gitlab",
            Self::Jira => "jira",
        }
    }
}

/// Run one built-in provider executable with protocol frames on stdout.
pub fn run_first_party_source(kind: FirstPartySource) -> ExitCode {
    // Library crates log through `tracing` (HS2-74JG7Z); without a subscriber this process
    // would drop their warnings. Diagnostics go to stderr; `RUST_LOG` overrides `warn`.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_target(false)
        .log_internal_errors(false)
        .try_init();
    let options = ServeOptions {
        version: env!("CARGO_PKG_VERSION").into(),
        capabilities: vec![v1::Capability {
            name: CAPABILITY.into(),
            features: Vec::new(),
        }],
        transports: vec![Transport::Json, Transport::Protobuf],
    };
    let handler = TicketSourceDispatcher::new(move |request| first_party_provider(kind, request));
    if let Err(error) = serve(
        std::io::stdin(),
        std::io::stdout(),
        &options,
        Arc::new(handler),
    ) {
        eprintln!("{} ticket source: {error}", kind.name());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn first_party_provider(
    kind: FirstPartySource,
    mut request: v1::TicketSourceConfigureRequest,
) -> Result<SharedProvider, PluginError> {
    if request.locator == verification::LOCATOR {
        return verification::provider(kind, request);
    }

    let token = request
        .credentials
        .remove("credential")
        .filter(|token| !token.is_empty())
        .ok_or_else(|| PluginError::new(code::AUTHENTICATION, "provider credential is required"))?;
    let settings = request
        .settings
        .into_iter()
        .map(|(key, raw)| {
            serde_json::from_str(&raw)
                .map(|value| (key, value))
                .map_err(|_| PluginError::invalid_argument("invalid encoded provider setting"))
        })
        .collect::<Result<_, _>>()?;
    let connection = ProviderConnection {
        id: request.connection_id,
        provider: kind.name().into(),
        locator: request.locator,
        name: None,
        default: false,
        settings: Value::Object(settings),
        disabled: false,
    };
    if matches!(kind, FirstPartySource::GitHub) {
        let config =
            crate::GitHubConfig::from_connection(&connection, token).map_err(provider_error)?;
        return Ok(Arc::new(crate::GitHubProvider::for_ticket_source(config)));
    }
    crate::live_provider(&connection, token).map_err(provider_error)
}
