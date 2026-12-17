//! A project's periodic activity digest (HS2-D33WPH): what happened in a time window,
//! what is at risk, and which decisions were recorded, built deterministically from the
//! index and the touched tickets' notes. No AI turn, no network, no writes.
//!
//! The same digest backs `hotsheet-cli digest` and the scheduled delivery (HS2-0JTWR2), so a
//! person can always pull exactly what would have been sent.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use hotsheet_model::Ulid;
use hotsheet_ticketing::TicketRow;
use hotsheet_ticketing::ops::TicketQuery;
use hotsheet_ticketing::{FsStore, StoreError};

use crate::{Index, IndexError};

/// A digest could not be read: the index query or a listed ticket file failed.
#[derive(Debug, thiserror::Error)]
pub enum DigestError {
    #[error(transparent)]
    Index(#[from] IndexError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// A ticket named in a digest section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestItem {
    pub slug: String,
    pub title: String,
    pub status: Option<String>,
}

/// A decision answered in the window: a `Selected choice:` note on a ticket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestDecision {
    pub slug: String,
    pub title: String,
    pub note_id: String,
    /// The first chosen option's label, as written after `Selected choice:`.
    pub choice: String,
}

/// One window of a store's activity, sections in reading order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Digest {
    pub since: String,
    pub until: String,
    pub created_count: usize,
    pub completed: Vec<DigestItem>,
    pub verified: Vec<DigestItem>,
    pub new_bugs: Vec<DigestItem>,
    /// Open tickets waiting on a person now (feedback needed).
    pub waiting_on_you: Vec<DigestItem>,
    /// Started work under a live claim whose ETA has passed by the end of the window.
    pub overdue: Vec<DigestItem>,
    pub decisions: Vec<DigestDecision>,
}

impl Digest {
    /// Nothing happened in the window, so a scheduled digest is not sent (HS2-D33WPH: "unless
    /// there was no activity during the time window"). Live state (waiting on you, overdue)
    /// is shown when a digest goes out, but never makes one go out by itself.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.created_count == 0
            && self.completed.is_empty()
            && self.verified.is_empty()
            && self.new_bugs.is_empty()
            && self.decisions.is_empty()
    }
}

const SELECTED_CHOICE: &str = "Selected choice:";

fn rfc3339(instant: OffsetDateTime) -> String {
    instant
        .to_offset(time::UtcOffset::UTC)
        .format(&Rfc3339)
        .unwrap_or_default()
}

fn item(row: &TicketRow) -> DigestItem {
    DigestItem {
        slug: row.slug.clone(),
        title: row.title.clone(),
        status: row.status.clone(),
    }
}

fn parse(raw: Option<&str>) -> Option<OffsetDateTime> {
    raw.and_then(|value| OffsetDateTime::parse(value, &Rfc3339).ok())
}

/// The window `[since, until)` of one store. `until` is also "now" for the state sections
/// (waiting on you, overdue), so a digest built for a past window still reads current state.
pub fn build(
    index: &Index,
    store: &FsStore,
    since: OffsetDateTime,
    until: OffsetDateTime,
) -> Result<Digest, DigestError> {
    let (from, to) = (rfc3339(since), rfc3339(until));
    let in_window = |raw: Option<&str>| parse(raw).is_some_and(|at| at >= since && at < until);
    let query = |q: TicketQuery| index.query(&q);

    let created = query(TicketQuery {
        created_after: Some(from.clone()),
        created_before: Some(to.clone()),
        ..Default::default()
    })?
    .into_iter()
    .filter(|row| in_window(row.created_at.as_deref()))
    .collect::<Vec<_>>();
    let new_bugs = created
        .iter()
        .filter(|row| row.category.as_deref() == Some("bug"))
        .map(item)
        .collect();
    let completed = query(TicketQuery {
        completed_after: Some(from.clone()),
        completed_before: Some(to.clone()),
        ..Default::default()
    })?
    .iter()
    .filter(|row| in_window(row.completed_at.as_deref()))
    .map(item)
    .collect();
    let verified = query(TicketQuery {
        verified_after: Some(from.clone()),
        verified_before: Some(to.clone()),
        ..Default::default()
    })?
    .iter()
    .filter(|row| in_window(row.verified_at.as_deref()))
    .map(item)
    .collect();
    let open = query(TicketQuery {
        open_only: true,
        ..Default::default()
    })?;
    let waiting_on_you = open
        .iter()
        .filter(|row| row.feedback_needed)
        .map(item)
        .collect();
    let overdue = open
        .iter()
        .filter(|row| {
            // A live claim (lease not yet expired) whose ETA has passed: someone holds the
            // work but it is late. An expired lease is no one's work, so it is not "overdue".
            row.status.as_deref() == Some("started")
                && row.claimed_by.is_some()
                && parse(row.claim_lease_expires_at.as_deref()).is_some_and(|lease| lease > until)
                && parse(row.claim_eta_at.as_deref()).is_some_and(|eta| eta < until)
        })
        .map(item)
        .collect();

    // Decisions: only tickets touched in the window can hold a note created in it.
    let touched = query(TicketQuery {
        updated_after: Some(from.clone()),
        ..Default::default()
    })?;
    let ids = touched
        .iter()
        .filter_map(|row| Ulid::from_string(&row.id).ok())
        .collect::<Vec<_>>();
    let mut decisions = Vec::new();
    for ticket in crate::read_listed_tickets(store, &ids)? {
        for note in &ticket.notes {
            if !note
                .created_at
                .instant()
                .is_some_and(|at| at >= since && at < until)
            {
                continue;
            }
            if let Some(choice) = selected_choice(&note.text) {
                decisions.push(DigestDecision {
                    slug: ticket.slug.clone(),
                    title: ticket.title.clone(),
                    note_id: note.id.to_string(),
                    choice,
                });
            }
        }
    }
    decisions.sort_by(|a, b| (&a.slug, &a.note_id).cmp(&(&b.slug, &b.note_id)));

    Ok(Digest {
        since: from,
        until: to,
        created_count: created.len(),
        completed,
        verified,
        new_bugs,
        waiting_on_you,
        overdue,
        decisions,
    })
}

/// The label of the first option under a `Selected choice:` line, without list or bold
/// markup: `- **Keep the drafts client-side (recommended).**` reads
/// `Keep the drafts client-side (recommended).`
fn selected_choice(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|line| line.starts_with(SELECTED_CHOICE))?;
    let option = lines.find(|line| line.starts_with('-') || line.starts_with('*'))?;
    let label = option
        .trim_start_matches(['-', '*'])
        .trim()
        .trim_matches('*')
        .trim();
    (!label.is_empty()).then(|| label.to_owned())
}

/// The digest as plain text for a terminal or a notification body.
#[must_use]
pub fn render_text(digest: &Digest, project: &str) -> String {
    let mut out = format!(
        "Activity digest for {project}, {} to {}\n",
        digest.since, digest.until
    );
    if digest.is_empty() {
        out.push_str("Nothing happened in this window.\n");
    }
    let section = |out: &mut String, title: &str, items: &[DigestItem]| {
        if items.is_empty() {
            return;
        }
        out.push_str(&format!("\n{title} ({})\n", items.len()));
        for item in items {
            out.push_str(&format!("- {} {}\n", item.slug, item.title));
        }
    };
    if !digest.is_empty() {
        out.push_str(&format!("\nCreated: {}\n", digest.created_count));
    }
    section(&mut out, "Completed", &digest.completed);
    section(&mut out, "Verified", &digest.verified);
    section(&mut out, "New bugs", &digest.new_bugs);
    section(&mut out, "Waiting on you", &digest.waiting_on_you);
    section(&mut out, "Overdue", &digest.overdue);
    if !digest.decisions.is_empty() {
        out.push_str(&format!("\nDecisions ({})\n", digest.decisions.len()));
        for decision in &digest.decisions {
            out.push_str(&format!(
                "- {} {}: {}\n",
                decision.slug, decision.title, decision.choice
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::selected_choice;

    #[test]
    fn hs2_d33wph_reads_the_first_selected_option_label() {
        assert_eq!(
            selected_choice("Selected choice:\n- **Keep the drafts client-side (recommended).**\n"),
            Some("Keep the drafts client-side (recommended).".into())
        );
        assert_eq!(
            selected_choice("Intro\n\nSelected choice:\n\n* Plain option\n- Second\n"),
            Some("Plain option".into())
        );
        assert_eq!(selected_choice("CHOICE: Which?\n- A\n- B\n"), None);
        assert_eq!(selected_choice("Selected choice:\nno list here\n"), None);
        assert_eq!(selected_choice("Selected choice:\n- \n"), None);
    }
}
