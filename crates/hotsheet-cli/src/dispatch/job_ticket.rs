//! HS2-YRGD70: discover a CI watch's ticket through linked Git source indexes.

use std::path::Path;

use anyhow::Result;
use hotsheet_jobs::TicketLink;
use hotsheet_model::{StartedPhase, Status, Ulid};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::checkouts::{CheckoutError, CheckoutRegistry};
use hotsheet_ticketing::{TicketQuery, provisional::ci_gate_commit};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(super) struct Candidate {
    pub connection_id: String,
    pub native_id: String,
    pub slug: String,
}

impl Candidate {
    pub fn link(&self) -> TicketLink {
        TicketLink {
            connection_id: self.connection_id.clone(),
            native_id: self.native_id.clone(),
        }
    }
}

pub(super) fn candidates(home: &Path, reference: &str, commit: &str) -> Result<Vec<Candidate>> {
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    let checkout = match registry.describe(reference) {
        Ok(checkout) => checkout,
        Err(CheckoutError::NotFound(_)) => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut matches = Vec::new();
    for source in checkout
        .sources
        .iter()
        .filter(|source| source.is_native_store())
    {
        let store = checkout.verified_git_source(&source.connection_id)?;
        let path = hotsheet_index::default_index_path(home, store.root())?;
        let index = hotsheet_index::Index::open_reconciled(&path, &store)?;
        let rows = index.query(&TicketQuery {
            status: Some(Status::Started),
            text: Some(commit.to_owned()),
            ..TicketQuery::default()
        })?;
        for row in rows {
            if row.started_phase.as_deref() != Some("final_testing") {
                continue;
            }
            // The index narrows the read; the latest marker in authoritative notes wins.
            let ticket = store.read_ticket(&Ulid::from_string(&row.id)?)?;
            if ticket.status == Status::Started
                && ticket.started_phase == Some(StartedPhase::FinalTesting)
                && ci_gate_commit(&ticket).is_some_and(|sha| sha.eq_ignore_ascii_case(commit))
            {
                matches.push(Candidate {
                    connection_id: source.connection_id.clone(),
                    native_id: ticket.id.to_string(),
                    slug: ticket.slug,
                });
            }
        }
    }
    matches.sort_by(|a, b| (&a.connection_id, &a.native_id).cmp(&(&b.connection_id, &b.native_id)));
    matches.dedup_by(|a, b| a.connection_id == b.connection_id && a.native_id == b.native_id);
    Ok(matches)
}

#[cfg(test)]
#[path = "job_ticket_tests.rs"]
mod tests;
