//! File a repair ticket for an exact, currently corrupt ticket path.

use crate::ops::{self, NewTicket};
use crate::{FsStore, StoreError};
use hotsheet_model::{NoteActor, Priority, Ticket, Timestamp, Ulid};
use std::path::Path;

pub const NEWER_FORMAT_MESSAGE: &str =
    "This ticket requires a newer Hot Sheet 2 version and cannot be safely auto-repaired.";

pub enum RepairTicketOutcome {
    NotCorrupt,
    UpgradeRequired,
    Existing(Ticket),
    Created(Ticket),
}

/// Revalidate the reported path and find or file its open repair ticket under the
/// same store transaction (HS2-CTX7A5, HS2-K4HPAN). The host can publish a
/// creation event there before another writer acquires the store lock.
pub fn file_repair_ticket(
    store: &FsStore,
    path: &str,
    now: Timestamp,
    created_by: Option<NoteActor>,
    on_created: impl FnOnce(&Ticket),
) -> Result<RepairTicketOutcome, StoreError> {
    store.with_ticket_transaction(|| {
        let listing = store.list_tickets_resilient()?;
        let Some(corrupt) = listing
            .corrupt
            .into_iter()
            .find(|item| item.path == Path::new(path))
        else {
            return Ok(RepairTicketOutcome::NotCorrupt);
        };
        if corrupt.error_code == "upgrade_required" {
            return Ok(RepairTicketOutcome::UpgradeRequired);
        }

        let marker = format!(
            "<!-- hotsheet:corrupt-repair {} -->",
            serde_json::to_string(path)?
        );
        if let Some(ticket) = listing
            .tickets
            .into_iter()
            .find(|ticket| ticket.details.contains(&marker) && ops::is_open(ticket))
        {
            return Ok(RepairTicketOutcome::Existing(ticket));
        }

        let identity = corrupt
            .slug
            .or_else(|| corrupt.id.map(|id| id.to_string()))
            .or_else(|| {
                corrupt
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "unreadable ticket".into());
        let details = format!(
            "Repair the corrupt Hot Sheet ticket file at `{path}`.\n\nThe parser reported:\n\n```text\n{}\n```\n\nPreserve all recoverable ticket content, rewrite it with the current canonical ticket format, and verify that Hot Sheet can parse and list it. Do not delete the file or discard content merely to make parsing succeed.\n\n{marker}",
            corrupt.error,
        );
        let ticket = ops::create_by(
            store,
            Ulid::new(),
            &store.metadata()?.ticket_prefix,
            now,
            NewTicket {
                title: format!("Repair corrupt ticket {identity}"),
                category: "bug".into(),
                priority: Priority::High,
                details,
                tags: vec!["corrupt-ticket".into(), "ai-repair".into()],
                up_next: true,
                ..NewTicket::default()
            },
            created_by,
        )?;
        on_created(&ticket);
        Ok(RepairTicketOutcome::Created(ticket))
    })
}
