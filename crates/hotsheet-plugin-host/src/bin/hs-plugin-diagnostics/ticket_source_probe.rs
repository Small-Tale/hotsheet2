//! HS2-5P32MR subprocess probe for ticket-source generation affinity.

use std::collections::HashMap;
use std::sync::Mutex;

use hotsheet_plugin_protocol::serve::{CallContext, Handler};
use hotsheet_plugin_protocol::ticket_source::{
    QUERY_AFTER_FEATURE, QUERY_STREAM_FEATURE, UPDATE_TIMING_FEATURE, method,
};
use hotsheet_plugin_protocol::{Payload, PluginError, code, v1};
use hotsheet_sync::LockExt;

use crate::ticket_source_grouped::{self as grouped, GroupedState};

/// HS2-GGZB37: the native id whose title reports the process id and configured token.
const PROCESS_ID: &str = "process";
/// HS2-PGJQQY: the native id whose read makes the probe process exit.
const CRASH_ID: &str = "crash";

#[derive(Default)]
pub struct TicketSourceProbe {
    counts: Mutex<HashMap<String, usize>>,
    tickets: Mutex<HashMap<(String, String), v1::TicketSourceTicket>>,
    uploads: Mutex<HashMap<String, ProbeUpload>>,
    received: Mutex<HashMap<String, Vec<u8>>>,
    /// HS2-GGZB37: the synthetic `token` credential each connection was configured with.
    tokens: Mutex<HashMap<String, String>>,
    /// HS2-9953F3: each connection's configured locator.
    locators: Mutex<HashMap<String, String>>,
    /// HS2-9953F3: grouped membership and the count of grouped calls received.
    grouped: Mutex<GroupedState>,
}

struct ProbeUpload {
    connection_id: String,
    size: u64,
    ticket: v1::TicketSourceRef,
    attachment: v1::TicketSourceAttachment,
    data: Vec<u8>,
}

impl TicketSourceProbe {
    fn read_ticket(&self, reference: &v1::TicketSourceRef) -> v1::TicketSourceTicket {
        let mut ticket = self
            .tickets
            .lock_or_recover()
            .get(&(reference.connection_id.clone(), reference.native_id.clone()))
            .cloned()
            .unwrap_or_else(|| sample_ticket(reference));
        ticket.group = self.grouped.lock_or_recover().group_of(reference);
        ticket
    }

    fn advertises_grouped(&self, connection_id: &str) -> bool {
        grouped::advertises(
            connection_id,
            self.locators
                .lock_or_recover()
                .get(connection_id)
                .map(String::as_str),
        )
    }

    /// HS2-9953F3: apply a staged Not Working report only after every upload checks out;
    /// a report whose note id was already applied answers with the current ticket.
    fn report_not_working(
        &self,
        request: v1::TicketSourceNotWorkingRequest,
    ) -> Result<v1::TicketSourceTicket, PluginError> {
        let reference = request
            .ticket
            .clone()
            .ok_or_else(|| PluginError::invalid_argument("missing ticket"))?;
        self.count(&reference.connection_id)?;
        let mut uploads = self.uploads.lock_or_recover();
        let mut tickets = self.tickets.lock_or_recover();
        let key = (reference.connection_id.clone(), reference.native_id.clone());
        let mut ticket = tickets
            .get(&key)
            .cloned()
            .unwrap_or_else(|| sample_ticket(&reference));
        let staged: Vec<String> = request
            .evidence
            .iter()
            .filter_map(|item| item.upload.as_ref().map(|upload| upload.upload_id.clone()))
            .collect();
        let discard = |uploads: &mut HashMap<String, ProbeUpload>| {
            for id in &staged {
                uploads.remove(id);
            }
        };
        if request
            .note_id
            .as_ref()
            .is_some_and(|id| ticket.notes.iter().any(|note| &note.id == id))
        {
            discard(&mut uploads);
            return Ok(ticket);
        }
        if request.expected_token.is_some() && request.expected_token != ticket.concurrency_token {
            discard(&mut uploads);
            let mut error = PluginError::new(code::CONFLICT, "provider reported stale write");
            error.stale = true;
            return Err(error);
        }
        let mut attachments = Vec::new();
        for item in &request.evidence {
            let upload = item
                .upload
                .as_ref()
                .ok_or_else(|| PluginError::invalid_argument("missing staged evidence"))?;
            let pending = uploads.get(&upload.upload_id).ok_or_else(|| {
                PluginError::invalid_argument("staged evidence is not in this process")
            })?;
            if pending.connection_id != reference.connection_id
                || pending.ticket != reference
                || pending.attachment.id != item.id
                || pending.size != pending.data.len() as u64
            {
                discard(&mut uploads);
                return Err(PluginError::invalid_argument("incomplete staged evidence"));
            }
            attachments.push(pending.attachment.clone());
        }
        if request
            .evidence
            .iter()
            .any(|item| item.filename == grouped::REJECTED_EVIDENCE)
        {
            discard(&mut uploads);
            return Err(PluginError::invalid_argument(
                "synthetic evidence was rejected",
            ));
        }
        let mut received = self.received.lock_or_recover();
        for id in &staged {
            let pending = uploads.remove(id).expect("checked staged evidence");
            received.insert(id.clone(), pending.data);
        }
        ticket.status = "not_started".into();
        ticket.updated_at = request.now.clone();
        ticket.concurrency_token = Some(format!("reported-{}", request.now));
        ticket.attachments.extend(attachments);
        if let Some(id) = request.note_id {
            ticket.notes.push(v1::TicketSourceNote {
                id,
                kind: "regular".into(),
                created_at: request.now.clone(),
                edited_at: request.now,
                text: request.note_text.unwrap_or_default(),
                ..Default::default()
            });
        }
        tickets.insert(key, ticket.clone());
        drop(tickets);
        ticket.group = self.grouped.lock_or_recover().group_of(&reference);
        Ok(ticket)
    }

    fn count(&self, connection_id: &str) -> Result<usize, PluginError> {
        self.counts
            .lock_or_recover()
            .get(connection_id)
            .copied()
            .ok_or_else(|| PluginError::invalid_argument("configuration missing in this process"))
    }
}

impl Handler for TicketSourceProbe {
    fn call(
        &self,
        name: &str,
        payload: Payload,
        context: &CallContext,
    ) -> Result<Payload, PluginError> {
        if name == method::CONFIGURE.name() {
            let configuration = method::CONFIGURE.decode_request(&payload)?;
            if let Some(value) = configuration.credentials.get("rejected_test_value") {
                // Deliberate probe of the host's protection against a bad diagnostic.
                return Err(PluginError::new(code::AUTHENTICATION, value));
            }
            if let Some(value) = configuration.credentials.get("echo_test_value") {
                // HS2-C5XDRN: a plugin that logs the credential it received.
                eprintln!("configured with {value}");
                eprintln!("Authorization: Bearer {value}");
            }
            self.locators.lock_or_recover().insert(
                configuration.connection_id.clone(),
                configuration.locator.clone(),
            );
            if let Some(token) = configuration.credentials.get("token") {
                self.tokens
                    .lock_or_recover()
                    .insert(configuration.connection_id.clone(), token.clone());
            }
            *self
                .counts
                .lock_or_recover()
                .entry(configuration.connection_id)
                .or_default() += 1;
            return Ok(context.reply(&v1::Empty {}));
        }
        if name == method::DESCRIBE.name() {
            let request = method::DESCRIBE.decode_request(&payload)?;
            if request.connection_id == "synthetic-echo-crash" {
                std::process::exit(7); // HS2-C5XDRN: crash after logging a credential
            }
            let count = self.count(&request.connection_id)?;
            let mut features = vec![count.to_string(), "update".into(), "attachments".into()];
            if request.connection_id == "synthetic-legacy-note-timing" {
                // HS2-5P32MR: these capabilities predate compound note error parity.
                features.extend([UPDATE_TIMING_FEATURE.into(), "notes".into()]);
            }
            if request.connection_id == "synthetic-attachment-transfer" {
                features.push("attachment_delete".into());
            }
            if request.connection_id == "synthetic-stream-limit" {
                features.extend([QUERY_STREAM_FEATURE.into(), QUERY_AFTER_FEATURE.into()]);
            }
            if self.advertises_grouped(&request.connection_id) {
                features.extend(["groups".into(), "not_working_report".into()]);
            }
            return Ok(context.reply(&v1::TicketSourceDescription {
                connection_id: request.connection_id,
                features,
                query_fields: Vec::new(),
            }));
        }
        if name == method::QUERY_STREAM.name() {
            let query = method::QUERY_STREAM.decode_request(&payload)?;
            self.count(&query.connection_id)?;
            let late_error = query
                .filters
                .as_ref()
                .and_then(|filters| filters.text.as_deref())
                == Some("synthetic-late-error");
            // A deliberately nonconforming fixture exercises the host's requested bound.
            for native_id in ["007", "008"] {
                let ticket = self.read_ticket(&v1::TicketSourceRef {
                    connection_id: query.connection_id.clone(),
                    native_id: native_id.into(),
                });
                context
                    .send_item(&ticket)
                    .map_err(|_| PluginError::unavailable("probe stream closed"))?;
                if late_error {
                    return Err(PluginError::unavailable(
                        "synthetic collection failed after a row",
                    ));
                }
            }
            return Ok(context.reply(&v1::Empty {}));
        }
        if name == method::QUERY_AFTER.name() {
            let query = method::QUERY_AFTER.decode_request(&payload)?;
            self.count(&query.connection_id)?;
            let items = ["007", "008"]
                .into_iter()
                .map(|native_id| v1::TicketSourceKeysetItem {
                    ticket: Some(self.read_ticket(&v1::TicketSourceRef {
                        connection_id: query.connection_id.clone(),
                        native_id: native_id.into(),
                    })),
                    resume: Some(format!("after-{native_id}")),
                })
                .collect();
            return Ok(context.reply(&v1::TicketSourceKeysetPage {
                items,
                exhausted: true,
            }));
        }
        if name == method::GET.name() {
            let reference = method::GET.decode_request(&payload)?;
            self.count(&reference.connection_id)?;
            if reference.native_id == CRASH_ID {
                // HS2-PGJQQY: exit without answering, as a crashing package would.
                std::process::exit(9);
            }
            let mut ticket = self.read_ticket(&reference);
            if reference.native_id == PROCESS_ID {
                // HS2-GGZB37: name the serving process and its configured synthetic token,
                // so a host test can see process reuse and credential rotation.
                let token = self.tokens.lock_or_recover();
                let token = token.get(&reference.connection_id);
                ticket.title = format!(
                    "pid {} token {}",
                    std::process::id(),
                    token.map_or("none", String::as_str)
                );
            }
            if reference.native_id == grouped::CALLS_ID {
                ticket.title = format!("calls {}", self.grouped.lock_or_recover().calls());
            }
            if reference.native_id == "wrong-scope" {
                ticket.ticket.as_mut().expect("probe ticket").connection_id =
                    "another-source".into();
            }
            return Ok(context.reply(&ticket));
        }
        if name == method::QUERY.name() {
            let query = method::QUERY.decode_request(&payload)?;
            self.count(&query.connection_id)?;
            let ticket = self.read_ticket(&v1::TicketSourceRef {
                connection_id: query.connection_id,
                native_id: "007".into(),
            });
            return Ok(context.reply(&v1::TicketSourceTickets {
                tickets: vec![ticket],
            }));
        }
        if name == method::UPDATE.name() {
            let update = method::UPDATE.decode_request(&payload)?;
            if update.started_phase.is_some() {
                return Err(PluginError::unsupported("started_phase"));
            }
            let reference = update
                .ticket
                .ok_or_else(|| PluginError::invalid_argument("missing ticket"))?;
            self.count(&reference.connection_id)?;
            let mut tickets = self.tickets.lock_or_recover();
            let ticket = tickets
                .entry((reference.connection_id.clone(), reference.native_id.clone()))
                .or_insert_with(|| sample_ticket(&reference));
            if update.expected_token.is_some() && update.expected_token != ticket.concurrency_token
            {
                let mut error = PluginError::new(code::CONFLICT, "provider reported stale write");
                error.stale = true;
                return Err(error);
            }
            if let Some(title) = update.title {
                ticket.title = title;
            }
            ticket.concurrency_token = Some("updated-token".into());
            return Ok(context.reply(ticket));
        }
        if name == method::BEGIN_ATTACHMENT_UPLOAD.name() {
            let request = method::BEGIN_ATTACHMENT_UPLOAD.decode_request(&payload)?;
            let ticket = request
                .ticket
                .ok_or_else(|| PluginError::invalid_argument("missing ticket"))?;
            let attachment = request
                .attachment
                .ok_or_else(|| PluginError::invalid_argument("missing attachment"))?;
            self.count(&ticket.connection_id)?;
            let connection_id = ticket.connection_id.clone();
            let upload_id = format!("{}:{}", connection_id, attachment.id);
            self.uploads.lock_or_recover().insert(
                upload_id.clone(),
                ProbeUpload {
                    connection_id: connection_id.clone(),
                    size: request.size_bytes,
                    ticket,
                    attachment,
                    data: Vec::new(),
                },
            );
            return Ok(context.reply(&v1::TicketSourceUploadRef {
                connection_id,
                upload_id,
            }));
        }
        if name == method::UPLOAD_CHUNK.name() {
            let request = method::UPLOAD_CHUNK.decode_request(&payload)?;
            let upload = request
                .upload
                .ok_or_else(|| PluginError::invalid_argument("missing upload"))?;
            let chunk = request
                .chunk
                .ok_or_else(|| PluginError::invalid_argument("missing chunk"))?;
            let mut uploads = self.uploads.lock_or_recover();
            let pending = uploads
                .get_mut(&upload.upload_id)
                .ok_or_else(|| PluginError::invalid_argument("unknown upload"))?;
            if pending.connection_id != upload.connection_id
                || chunk.offset != pending.data.len() as u64
                || chunk.data.is_empty()
                || chunk.data.len() > 1024 * 1024
            {
                return Err(PluginError::invalid_argument("invalid chunk"));
            }
            if pending.attachment.filename == grouped::CRASH_EVIDENCE {
                // HS2-9953F3: lose every staged upload, as a crashing package would.
                std::process::exit(9);
            }
            pending.data.extend(chunk.data);
            return Ok(context.reply(&v1::Empty {}));
        }
        if name == method::COMMIT_ATTACHMENT_UPLOAD.name() {
            let upload = method::COMMIT_ATTACHMENT_UPLOAD.decode_request(&payload)?;
            let pending = self
                .uploads
                .lock_or_recover()
                .remove(&upload.upload_id)
                .ok_or_else(|| PluginError::invalid_argument("unknown upload"))?;
            if pending.connection_id != upload.connection_id
                || pending.size != pending.data.len() as u64
            {
                return Err(PluginError::invalid_argument("incomplete upload"));
            }
            self.received
                .lock_or_recover()
                .insert(upload.upload_id, pending.data);
            let mut ticket = self.read_ticket(&pending.ticket);
            ticket.attachments.push(pending.attachment);
            return Ok(context.reply(&ticket));
        }
        if name == method::GET_ATTACHMENT.name() {
            let request = method::GET_ATTACHMENT.decode_request(&payload)?;
            let reference = request
                .ticket
                .ok_or_else(|| PluginError::invalid_argument("missing ticket"))?;
            self.count(&reference.connection_id)?;
            let append = |offset, data| {
                context
                    .send_item(&v1::TicketSourceChunk { offset, data })
                    .map_err(|error| PluginError::unavailable(error.to_string()))
            };
            let upload_id = format!("{}:{}", reference.connection_id, request.attachment_id);
            if let Some(bytes) = self.received.lock_or_recover().get(&upload_id) {
                for (index, part) in bytes.chunks(1024 * 1024).enumerate() {
                    append((index * 1024 * 1024) as u64, part.to_vec())?;
                }
                return Ok(context.reply(&v1::Empty {}));
            }
            append(0, vec![1, 2])?;
            append(
                if request.attachment_id == "invalid-offset" {
                    8
                } else {
                    2
                },
                vec![3, 255],
            )?;
            return Ok(context.reply(&v1::Empty {}));
        }
        if name == method::GROUP_DIRECTORY.name() {
            let request = method::GROUP_DIRECTORY.decode_request(&payload)?;
            self.count(&request.connection_id)?;
            let mut state = self.grouped.lock_or_recover();
            state.record_call();
            return Ok(context.reply(&state.directory(&request.connection_id)));
        }
        if name == method::SET_GROUP_OF_MEMBERS.name() {
            let request = method::SET_GROUP_OF_MEMBERS.decode_request(&payload)?;
            self.count(&request.connection_id)?;
            let (changed, updated) = {
                let mut state = self.grouped.lock_or_recover();
                state.record_call();
                state.set_group_of_members(&request)?
            };
            let connection_id = GroupedState::reply_connection(&request);
            let tickets = changed
                .into_iter()
                .map(|native_id| {
                    let mut ticket = self.read_ticket(&v1::TicketSourceRef {
                        connection_id: request.connection_id.clone(),
                        native_id: native_id.clone(),
                    });
                    ticket.ticket = Some(v1::TicketSourceRef {
                        connection_id: connection_id.clone(),
                        native_id,
                    });
                    ticket.group = request.to.clone();
                    ticket
                })
                .collect();
            return Ok(context.reply(&v1::TicketSourceGroupWrite { tickets, updated }));
        }
        if name == method::REPORT_NOT_WORKING.name() {
            let request = method::REPORT_NOT_WORKING.decode_request(&payload)?;
            self.grouped.lock_or_recover().record_call();
            return Ok(context.reply(&self.report_not_working(request)?));
        }
        if name == method::WATCH.name() {
            let request = method::WATCH.decode_request(&payload)?;
            self.count(&request.connection_id)?;
            context
                .send_item(&v1::TicketSourceChange {
                    ticket: Some(v1::TicketSourceRef {
                        connection_id: request.connection_id,
                        native_id: "007".into(),
                    }),
                    kind: v1::TicketSourceChangeKind::Upsert as i32,
                    cursor: request.cursor.unwrap_or_default(),
                })
                .map_err(|error| PluginError::unavailable(error.to_string()))?;
            return Ok(context.reply(&v1::Empty {}));
        }
        Err(PluginError::unsupported(name))
    }
}

fn sample_ticket(reference: &v1::TicketSourceRef) -> v1::TicketSourceTicket {
    v1::TicketSourceTicket {
        ticket: Some(reference.clone()),
        slug: "SYN-7".into(),
        title: "Probe ticket".into(),
        category: "task".into(),
        priority: "default".into(),
        status: "not_started".into(),
        concurrency_token: Some("first-token".into()),
        ..Default::default()
    }
}
