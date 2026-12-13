//! Ticket-source method names and handling of credential-bearing configuration.
use std::fmt;
use std::marker::PhantomData;

use serde::de::DeserializeOwned;

use crate::{Payload, PluginError, v1};

/// Capability name in the plugin manifest and handshake.
pub const CAPABILITY: &str = "ticket_source";

/// The isolated connection id used by an installed-plugin conformance check.
pub const VERIFICATION_CONNECTION_ID: &str = "hotsheet-verify";
/// Locate the plugin's synthetic fixture, without an account or credentials.
pub const VERIFICATION_LOCATOR: &str = "hotsheet://verification";

/// The provider can send collection results one ticket at a time.
pub const QUERY_STREAM_FEATURE: &str = "query_stream";
/// The provider preserves a bounded source cursor through QueryPage.
pub const QUERY_PAGE_FEATURE: &str = "query_page";
/// The provider supports checkout keyset continuation through QueryAfter.
pub const QUERY_AFTER_FEATURE: &str = "query_after";
/// Return source-wide navigation counts and the requested completion buckets through Summary.
pub const SUMMARY_FEATURE: &str = "summary";
/// Read a full ticket through a provider-accepted alias in its own connection.
pub const GET_RESOLVED_FEATURE: &str = "get_resolved";
/// Look up the ticket created by an existing transfer operation.
pub const FIND_TRANSFER_FEATURE: &str = "find_transfer";
/// Resolve a provider-accepted alias through a scoped read before storing a reference.
pub const RESOLVE_NATIVE_ID_FEATURE: &str = "resolve_native_id";
/// The provider reports its field mutation timings through UpdateTimed.
pub const UPDATE_TIMING_FEATURE: &str = "update_timing";
/// AddNote preserves the legacy feedback-target refusal after a timed field write.
pub const COMPOUND_NOTE_APPEND_FEATURE: &str = "compound_note_append";
/// The provider can assign the current credential's user through AssignCurrentUser.
pub const ASSIGN_CURRENT_USER_FEATURE: &str = "assign_current_user";
/// The provider can restore a ticket from its own Trash through Restore.
pub const RESTORE_FEATURE: &str = "restore";
/// Permanently delete a native ticket after rechecking that it remains in Trash.
pub const PURGE_TRASHED_FEATURE: &str = "purge_trashed";
/// Stream the visible rendition or original bytes of a qualified ticket attachment.
pub const ATTACHMENT_READ_FEATURE: &str = "attachment_read";
/// Stage and commit contiguous chunks for a qualified attachment upload.
pub const ATTACHMENT_UPLOAD_FEATURE: &str = "attachment_upload";
/// DeleteAttachment reports which caller-supplied native ID failed validation.
pub const ATTACHMENT_DELETE_IDS_FEATURE: &str = "attachment_delete_ids";
/// SetAttachmentMarkup preserves qualified revision and validation diagnostics.
pub const ATTACHMENT_MARKUP_FEATURE: &str = "attachment_markup";
/// The field names used in typed attachment mutation errors.
pub const ATTACHMENT_ID_FIELD: &str = "attachment_id";
pub const TICKET_ID_FIELD: &str = "native_id";

pub use crate::v1::ticket_source_methods as method;

/// A generated unary entry point tying its wire name to its request and reply.
pub struct UnaryMethod<Request, Reply> {
    name: &'static str,
    types: PhantomData<fn(Request) -> Reply>,
}

impl<Request, Reply> UnaryMethod<Request, Reply> {
    pub(crate) const fn new(name: &'static str) -> Self {
        Self {
            name,
            types: PhantomData,
        }
    }

    /// The exact RPC name.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Invalid request errors omit potentially sensitive values.
    pub fn decode_request(&self, payload: &Payload) -> Result<Request, PluginError>
    where
        Request: prost::Message + Default + DeserializeOwned,
    {
        decode_payload(payload)
    }

    /// Invalid reply errors omit potentially sensitive values.
    pub fn decode_reply(&self, payload: &Payload) -> Result<Reply, PluginError>
    where
        Reply: prost::Message + Default + DeserializeOwned,
    {
        decode_payload(payload)
    }
}

/// A generated streaming entry point; its successful final reply is Empty.
pub struct StreamMethod<Request, Item> {
    name: &'static str,
    types: PhantomData<fn(Request) -> Item>,
}

impl<Request, Item> StreamMethod<Request, Item> {
    pub(crate) const fn new(name: &'static str) -> Self {
        Self {
            name,
            types: PhantomData,
        }
    }

    /// The exact RPC name.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Invalid request errors omit potentially sensitive values.
    pub fn decode_request(&self, payload: &Payload) -> Result<Request, PluginError>
    where
        Request: prost::Message + Default + DeserializeOwned,
    {
        decode_payload(payload)
    }

    /// Invalid stream item errors omit potentially sensitive values.
    pub fn decode_item(payload: &Payload) -> Result<Item, PluginError>
    where
        Item: prost::Message + Default + DeserializeOwned,
    {
        decode_payload(payload)
    }

    /// Invalid final reply errors omit potentially sensitive values.
    pub fn decode_reply(payload: &Payload) -> Result<v1::Empty, PluginError> {
        decode_payload(payload)
    }
}

fn decode_payload<T>(payload: &Payload) -> Result<T, PluginError>
where
    T: prost::Message + Default + DeserializeOwned,
{
    payload
        .decode()
        .map_err(|_| PluginError::invalid_argument("malformed ticket-source payload"))
}

macro_rules! redacted_debug {
    ($($name:ident),+ $(,)?) => {$(
        impl fmt::Debug for v1::$name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    )+};
}

redacted_debug!(
    TicketSourceConfigureRequest,
    TicketSourceWebhookRequest,
    TicketSourceAuthPrompt,
    TicketSourceCompleteAuthRequest,
    TicketSourceAuthCredentials,
    HostStoreCredentialRequest,
);
