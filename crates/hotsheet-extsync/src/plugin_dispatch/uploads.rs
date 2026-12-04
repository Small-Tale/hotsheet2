//! Staged attachment writes tied to one plugin process and qualified connection.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hotsheet_model::Ulid;
use hotsheet_plugin_host::ticket_source_ticket::decode_attachment;
use hotsheet_plugin_protocol::{PluginError, code, v1};
use hotsheet_ticketing::wire::ApiAttachment;

use super::{SharedProvider, TicketSourceDispatcher, encode_scoped_ticket, provider_error};

const CHUNK_BYTES: usize = 1024 * 1024;
const MAX_ATTACHMENT_BYTES: u64 = 100 * CHUNK_BYTES as u64;
const STAGED_LIFETIME: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub(super) struct Uploads {
    stages: Mutex<HashMap<(String, String), Upload>>,
}

struct Upload {
    provider: SharedProvider,
    ticket: v1::TicketSourceRef,
    attachment: ApiAttachment,
    file: File,
    received: u64,
    expected: u64,
    updated_at: Instant,
}

impl TicketSourceDispatcher {
    pub(super) fn begin_attachment_upload(
        &self,
        request: v1::TicketSourceBeginAttachmentUploadRequest,
    ) -> Result<v1::TicketSourceUploadRef, PluginError> {
        let ticket = request
            .ticket
            .ok_or_else(|| PluginError::invalid_argument("missing upload ticket"))?;
        if ticket.native_id.is_empty() || request.size_bytes > MAX_ATTACHMENT_BYTES {
            return Err(PluginError::invalid_argument(
                "invalid attachment upload ticket or size",
            ));
        }
        let provider = self.provider(&ticket.connection_id)?;
        let attachment = request
            .attachment
            .ok_or_else(|| PluginError::invalid_argument("missing attachment metadata"))?;
        let attachment = decode_attachment(attachment)?;
        let id = v1::TicketSourceUploadRef {
            connection_id: ticket.connection_id.clone(),
            upload_id: Ulid::new().to_string(),
        };
        let file = tempfile::tempfile_in(".")
            .map_err(|_| PluginError::unavailable("attachment staging failed"))?;
        self.uploads.with_stages(|stages| {
            stages.insert(
                key(&id),
                Upload {
                    provider,
                    ticket,
                    attachment,
                    file,
                    received: 0,
                    expected: request.size_bytes,
                    updated_at: Instant::now(),
                },
            );
            Ok(())
        })?;
        Ok(id)
    }

    pub(super) fn upload_chunk(
        &self,
        request: v1::TicketSourceUploadChunkRequest,
    ) -> Result<v1::Empty, PluginError> {
        let id = request.upload.ok_or_else(missing_upload)?;
        let chunk = request
            .chunk
            .ok_or_else(|| PluginError::invalid_argument("missing attachment chunk"))?;
        self.uploads.with_stages(|stages| {
            let id = key(&id);
            let stage = stages.get_mut(&id).ok_or_else(missing_upload)?;
            let next = chunk.offset.saturating_add(chunk.data.len() as u64);
            if chunk.offset != stage.received
                || chunk.data.is_empty()
                || chunk.data.len() > CHUNK_BYTES
                || next > stage.expected
            {
                return Err(PluginError::invalid_argument(
                    "invalid attachment chunk offset or size",
                ));
            }
            if stage.file.write_all(&chunk.data).is_err() {
                stages.remove(&id);
                return Err(PluginError::unavailable("attachment staging write failed"));
            }
            stage.received = next;
            stage.updated_at = Instant::now();
            Ok(v1::Empty {})
        })
    }

    pub(super) fn commit_attachment_upload(
        &self,
        request: v1::TicketSourceUploadRef,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let mut stage = self
            .uploads
            .with_stages(|stages| stages.remove(&key(&request)).ok_or_else(missing_upload))?;
        if stage.received != stage.expected {
            return Err(PluginError::invalid_argument(
                "attachment upload is incomplete",
            ));
        }
        let mut bytes = Vec::new();
        stage
            .file
            .seek(SeekFrom::Start(0))
            .and_then(|_| stage.file.read_to_end(&mut bytes))
            .map_err(|_| PluginError::unavailable("attachment staging read failed"))?;
        if bytes.len() as u64 != stage.expected {
            return Err(PluginError::unavailable("attachment staging size changed"));
        }
        let ticket = stage
            .provider
            .add_attachment(&stage.ticket.native_id, stage.attachment, bytes)
            .map_err(provider_error)?;
        if ticket.native_id != stage.ticket.native_id {
            return Err(PluginError::internal(
                "provider returned a different upload ticket",
            ));
        }
        encode_scoped_ticket(&stage.ticket.connection_id, ticket)
    }
}

impl Uploads {
    fn with_stages<T>(
        &self,
        apply: impl FnOnce(&mut HashMap<(String, String), Upload>) -> Result<T, PluginError>,
    ) -> Result<T, PluginError> {
        let mut stages = self
            .stages
            .lock()
            .map_err(|_| PluginError::internal("attachment staging lock is unavailable"))?;
        stages.retain(|_, stage| stage.updated_at.elapsed() < STAGED_LIFETIME);
        apply(&mut stages)
    }
}

fn key(id: &v1::TicketSourceUploadRef) -> (String, String) {
    (id.connection_id.clone(), id.upload_id.clone())
}

fn missing_upload() -> PluginError {
    PluginError::new(code::NOT_FOUND, "attachment upload was not found")
}
