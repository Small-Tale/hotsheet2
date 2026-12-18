//! The checkout-wide note-doctor sweep (HS2-ZD72B0): HS2-AYSFZ1's open-ticket sweep run
//! over every ticket source linked to one checkout, each finding labelled with the source's
//! connection id and qualified ticket id. Markdown/Git sources are swept; every other
//! provider is listed as `unsupported`, and a Git source that cannot be read is listed as
//! `unavailable`, so no linked source is skipped silently. Read-only: the caller supplies
//! the open tickets of each Git source (through its index where it holds one).

use hotsheet_model::Ticket;
use hotsheet_model::note_doctor::{NoteDoctorSweepTicket, UnknownFinding, sweep_notes};
use serde::Serialize;

use crate::checkouts::TicketSource;
use crate::provider_kind::ProviderIdentity;

/// How one linked source took part in a checkout-wide sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceSweepStatus {
    /// A Markdown/Git store whose open tickets were read and diagnosed.
    Swept,
    /// A provider whose notes the doctor cannot read (GitHub, Jira, GitLab, installed).
    Unsupported,
    /// A Markdown/Git store that could not be opened or read.
    Unavailable,
}

/// One linked source's row in [`CheckoutNoteDoctorSweep::sources`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoteDoctorSourceSweep {
    pub connection_id: String,
    pub provider: String,
    pub status: SourceSweepStatus,
    /// Open tickets read from this source; zero unless `status` is `swept`.
    pub tickets_scanned: usize,
    /// Why the source was not swept; absent when it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One open ticket with findings, labelled with the source that holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckoutNoteDoctorTicket {
    pub connection_id: String,
    /// `connection_id:ticket ULID`, the id checkout routes accept.
    pub qualified_id: String,
    #[serde(flatten)]
    pub ticket: NoteDoctorSweepTicket,
}

/// The read-only checkout-wide sweep. `tickets_scanned` sums the swept sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckoutNoteDoctorSweep {
    pub checkout_id: String,
    pub finding: Option<String>,
    pub tickets_scanned: usize,
    pub tickets: Vec<CheckoutNoteDoctorTicket>,
    pub sources: Vec<NoteDoctorSourceSweep>,
}

/// The reason given for a linked source the doctor cannot read.
#[must_use]
pub fn unsupported_reason(provider: &str) -> String {
    format!("note doctor reads Markdown/Git ticket notes only; {provider} notes are not swept")
}

/// Sweep each source in `sources` (registry order). `read_open` returns the open tickets of
/// one Git source, or a reason it could not be read; it is never called for another provider
/// or after an unknown `finding`, which is refused before any source is read.
///
/// # Errors
/// [`UnknownFinding`] when `finding` names no known finding id.
pub fn sweep_checkout_notes(
    checkout_id: &str,
    sources: &[TicketSource],
    finding: Option<&str>,
    mut read_open: impl FnMut(&TicketSource) -> Result<Vec<Ticket>, String>,
) -> Result<CheckoutNoteDoctorSweep, UnknownFinding> {
    let finding = hotsheet_model::note_doctor::parse_finding_filter(finding)?;
    let mut sweep = CheckoutNoteDoctorSweep {
        checkout_id: checkout_id.to_owned(),
        finding: finding.map(str::to_owned),
        tickets_scanned: 0,
        tickets: Vec::new(),
        sources: Vec::with_capacity(sources.len()),
    };
    for source in sources {
        let mut row = NoteDoctorSourceSweep {
            connection_id: source.connection_id.clone(),
            provider: source.provider.clone(),
            status: SourceSweepStatus::Unsupported,
            tickets_scanned: 0,
            reason: None,
        };
        if source.is_external_provider() {
            row.reason = Some(unsupported_reason(&source.provider));
            sweep.sources.push(row);
            continue;
        }
        match read_open(source) {
            Ok(tickets) => {
                let store = sweep_notes(&tickets, finding)?;
                row.status = SourceSweepStatus::Swept;
                row.tickets_scanned = store.tickets_scanned;
                sweep.tickets_scanned += store.tickets_scanned;
                sweep
                    .tickets
                    .extend(
                        store
                            .tickets
                            .into_iter()
                            .map(|ticket| CheckoutNoteDoctorTicket {
                                connection_id: source.connection_id.clone(),
                                qualified_id: format!(
                                    "{}:{}",
                                    source.connection_id, ticket.ticket_id
                                ),
                                ticket,
                            }),
                    );
            }
            Err(reason) => {
                row.status = SourceSweepStatus::Unavailable;
                row.reason = Some(reason);
            }
        }
        sweep.sources.push(row);
    }
    Ok(sweep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_model::{Note, NoteKind, Status, Timestamp, Ulid};

    fn source(connection_id: &str, provider: &str) -> TicketSource {
        TicketSource {
            connection_id: connection_id.into(),
            provider: provider.into(),
            locator: format!("synthetic/{connection_id}"),
        }
    }

    fn ticket(slug: &str, status: Status, text: &str) -> Ticket {
        Ticket {
            id: Ulid::new(),
            slug: slug.into(),
            title: format!("Synthetic {slug}"),
            status,
            notes: vec![Note {
                id: Ulid::new(),
                kind: NoteKind::Regular,
                kind_explicit: false,
                created_at: Timestamp::new("2026-01-01T00:01:00Z"),
                edited_at: Timestamp::new("2026-01-01T00:01:00Z"),
                summary: None,
                confidence: None,
                feedback_for: None,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: None,
                text: text.into(),
            }],
            ..Ticket::default()
        }
    }

    /// HS2-ZD72B0: two Git sources are swept in registry order with each finding labelled by
    /// source; a provider source is `unsupported` and never read; an unreadable Git source is
    /// `unavailable` with its reason; `finding` filters every source; an unknown finding id
    /// is refused before any source is read.
    #[test]
    fn hs2_zd72b0_checkout_sweep_labels_sources_and_reports_unsupported_ones() {
        let first = vec![
            ticket("AA-1", Status::Started, r"one\ntwo"),
            ticket("AA-2", Status::NotStarted, "Plain progress."),
            ticket("AA-3", Status::Completed, r"closed\nnote"),
        ];
        let second = vec![ticket("BB-1", Status::Backlog, r"three\nfour")];
        let sources = [
            source("aaaa", "git"),
            source("synthetic-github", "github"),
            source("bbbb", "git"),
            source("gone", "git"),
        ];
        let read = std::cell::RefCell::new(Vec::new());
        let mut reader = |source: &TicketSource| {
            read.borrow_mut().push(source.connection_id.clone());
            match source.connection_id.as_str() {
                "aaaa" => Ok(first.clone()),
                "bbbb" => Ok(second.clone()),
                _ => Err("linked Git store is unavailable".to_owned()),
            }
        };
        let sweep = sweep_checkout_notes("project-1234", &sources, None, &mut reader).unwrap();
        assert_eq!(
            *read.borrow(),
            ["aaaa", "bbbb", "gone"],
            "the provider is never read"
        );
        assert_eq!(sweep.checkout_id, "project-1234");
        assert_eq!(sweep.tickets_scanned, 3, "closed tickets are not scanned");
        let labelled: Vec<_> = sweep
            .tickets
            .iter()
            .map(|row| (row.connection_id.as_str(), row.ticket.slug.as_str()))
            .collect();
        assert_eq!(labelled, [("aaaa", "AA-1"), ("bbbb", "BB-1")]);
        assert_eq!(
            sweep.tickets[1].qualified_id,
            format!("bbbb:{}", second[0].id)
        );
        let statuses: Vec<_> = sweep
            .sources
            .iter()
            .map(|row| (row.connection_id.as_str(), row.status, row.tickets_scanned))
            .collect();
        assert_eq!(
            statuses,
            [
                ("aaaa", SourceSweepStatus::Swept, 2),
                ("synthetic-github", SourceSweepStatus::Unsupported, 0),
                ("bbbb", SourceSweepStatus::Swept, 1),
                ("gone", SourceSweepStatus::Unavailable, 0),
            ]
        );
        assert_eq!(
            sweep.sources[1].reason.as_deref(),
            Some(unsupported_reason("github").as_str())
        );
        assert!(sweep.sources[0].reason.is_none());
        let json = serde_json::to_value(&sweep).unwrap();
        assert_eq!(json["tickets"][0]["slug"], "AA-1", "{json}");
        assert_eq!(
            json["tickets"][0]["findings"][0]["id"],
            "literal_backslash_n"
        );
        assert_eq!(json["sources"][1]["status"], "unsupported");
        assert!(json["sources"][0].get("reason").is_none(), "{json}");

        let filtered = sweep_checkout_notes(
            "project-1234",
            &sources,
            Some("unparsed_choice"),
            &mut reader,
        )
        .unwrap();
        assert_eq!(filtered.finding.as_deref(), Some("unparsed_choice"));
        assert!(filtered.tickets.is_empty());
        assert_eq!(filtered.tickets_scanned, 3);

        read.borrow_mut().clear();
        let mut untouched = |source: &TicketSource| {
            read.borrow_mut().push(source.connection_id.clone());
            Ok(Vec::new())
        };
        let error =
            sweep_checkout_notes("project-1234", &sources, Some("unflagged"), &mut untouched)
                .unwrap_err();
        assert_eq!(error.0, "unflagged");
        assert!(
            read.borrow().is_empty(),
            "an unknown finding reads no source"
        );
    }

    /// HS2-ZD72B0: a checkout that links only provider sources still answers, listing each
    /// as unsupported with nothing scanned.
    #[test]
    fn hs2_zd72b0_provider_only_checkout_lists_every_source_as_unsupported() {
        let sources = [source("jira-1", "jira"), source("gitlab-1", "gitlab")];
        let sweep = sweep_checkout_notes("remote-only", &sources, None, |_| {
            panic!("no Git source to read")
        })
        .unwrap();
        assert_eq!(sweep.tickets_scanned, 0);
        assert!(sweep.tickets.is_empty());
        assert!(
            sweep
                .sources
                .iter()
                .all(|row| row.status == SourceSweepStatus::Unsupported && row.reason.is_some())
        );
    }
}
