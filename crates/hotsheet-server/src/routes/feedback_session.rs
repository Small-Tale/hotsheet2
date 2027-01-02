//! HS2-25TP3N: route a human ticket note to a live AI session in its checkout.
//! HS2-H9Z9KZ: external provider tickets use the same routing best-effort, without a
//! persisted delivery record; the human note itself is the durable record.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_aitools::session_push::PushMessage;
use hotsheet_model::{AttachmentActorRole, NoteKind, Status, Ticket, Ulid};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::{ApiNote, ApiTicket, checkouts::Checkout, ops};
use serde::{Deserialize, Serialize};

use crate::api_error::ApiError;
use crate::multistore::StoreEntry;
use crate::routes::checkout_tickets::checkout_ticket_owner;
use crate::routes::feedback_journal::{self, Admission, Journal, JournalEntry, JournalState};
use crate::routes::project_tools::checkout_settings;
use crate::routes::{permissions, session_messages, terminals};
use crate::{AppState, now};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Channel {
    Terminal,
    Drive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub(crate) id: String,
    pub(crate) tool: String,
    pub(crate) worker: String,
    pub(crate) project: String,
    /// A client-owned drive is attached to one ticket source; terminals serve the project.
    pub(crate) source: Option<String>,
    pub(crate) channel: Channel,
    /// When the terminal's connection registered (Unix ms); orders the primary (HS2-DB2FQ2).
    pub(crate) started_at_ms: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Direct(Candidate),
    Choose(Vec<Candidate>),
    Start,
}

/// A short-lived in-process reservation held while one attempt delivers a note. Across a
/// restart the delivery journal and the activity note guard retry (HS2-WKRFD5).
pub(crate) type Reservations = Arc<Mutex<HashSet<String>>>;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SessionChoice {
    pub(crate) id: String,
    pub(crate) tool: String,
    /// The session's claim worker id, so a client can name the ticket it works (HS2-5MCAKY).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) worker: String,
}

/// HS2-XG3RP6: why a session received a person's note, so clients and the CLI can say where
/// it went and the delivery activity note records it.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RouteReason {
    /// The session whose worker holds the ticket's live claim (HS2-25TP3N).
    LiveClaim,
    /// The AI that asked the FEEDBACK NEEDED question the note answers (HS2-N5BDE4).
    Asker,
    /// The ticket's last session: the newest worker in the ticket's claim history or AI notes
    /// that still has a live session (HS2-XG3RP6, see [`last_sessions`]).
    LastSession,
    /// The terminal a person chose as the project's feedback session (HS2-H3S7YQ).
    ChosenPrimary,
    /// The project's derived primary: its oldest push-capable terminal (HS2-DB2FQ2).
    Primary,
    /// The only session that can see the ticket's checkout and source.
    OnlySession,
    /// The person picked it in the Choose an AI Session prompt.
    PersonChose,
}

impl RouteReason {
    /// The trailing clause of the delivery activity note (HS2-XG3RP6). `worker` is the
    /// receiving session's worker id; `fallback_from` the ticket's last session when it could
    /// not be reached.
    pub(crate) fn clause(self, worker: &str, fallback_from: Option<&str>) -> String {
        let by = |what: &str| {
            if worker.is_empty() {
                what.to_string()
            } else {
                format!("{what}, worker {worker}")
            }
        };
        let mut clause = match self {
            Self::LiveClaim => by("the ticket's live claim"),
            Self::Asker => by("the AI that asked"),
            Self::LastSession => by("the ticket's last session"),
            Self::ChosenPrimary => "the project's chosen feedback session".to_string(),
            Self::Primary => "the project's primary feedback session".to_string(),
            Self::OnlySession => "the only session in the project".to_string(),
            Self::PersonChose => "chosen by the person".to_string(),
        };
        if let Some(last) = fallback_from {
            clause.push_str(&format!(
                "; the ticket's last session, worker {last}, is not connected"
            ));
        }
        clause
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum Delivery {
    Sent {
        note_id: String,
        connection_id: String,
        /// Why this session received the note (HS2-XG3RP6).
        route: RouteReason,
        tool: String,
        /// The receiving session's claim worker id, when it has one.
        #[serde(skip_serializing_if = "String::is_empty")]
        worker: String,
        /// The ticket's last session, when it could not be reached and the note went to the
        /// fallback instead (HS2-XG3RP6).
        #[serde(skip_serializing_if = "Option::is_none")]
        fallback_from: Option<String>,
    },
    Queued {
        note_id: String,
        connection_id: String,
        route: RouteReason,
        tool: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        worker: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        fallback_from: Option<String>,
    },
    Choose {
        note_id: String,
        sessions: Vec<SessionChoice>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fallback_from: Option<String>,
    },
    Start {
        note_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        fallback_from: Option<String>,
    },
    /// Best-effort delivery failed; the saved note reaches the AI when it next reads the
    /// ticket (HS2-H9Z9KZ).
    NotShared { note_id: String },
}

/// HS2-XG3RP6: the ticket's AI sessions, newest first, read from the records the ticket
/// already keeps: each claim-history event (claim, renew, release) names its worker, and each
/// AI-authored note with an actor id names its writer. Both ids are write-time ULIDs, so they
/// order the records in time. A person's and Hot Sheet's own records never count. Routing
/// treats the newest of these workers that has a live session as the ticket's last session.
pub(crate) fn last_sessions(ticket: &Ticket) -> Vec<&str> {
    let mut records = ticket
        .claim_history
        .iter()
        .map(|event| (event.id, event.worker.as_str()))
        .chain(ticket.notes.iter().filter_map(|note| {
            note.actor
                .as_ref()
                .filter(|actor| actor.role == AttachmentActorRole::Ai)
                .and_then(|actor| actor.id.as_deref())
                .map(|worker| (note.id, worker))
        }))
        .filter(|(_, worker)| !worker.trim().is_empty())
        .collect::<Vec<_>>();
    records.sort_by_key(|record| std::cmp::Reverse(record.0));
    let mut seen = HashSet::new();
    records
        .into_iter()
        .filter_map(|(_, worker)| seen.insert(worker).then_some(worker))
        .collect()
}

fn choice(candidate: &Candidate) -> SessionChoice {
    SessionChoice {
        id: candidate.id.clone(),
        tool: candidate.tool.clone(),
        worker: candidate.worker.clone(),
    }
}

/// The wake-up text pushed into a session. HS2-KNRRCF: Claude Code 2.1.326 labels every
/// inbox message as coming from another Claude session and tells the model never to treat
/// it as the user's approval, so the text says it is a notice from Hot Sheet that carries
/// no decision, and that the person's answer is their own note on the named ticket (which
/// the AI reads from the store, attributed to them).
pub(crate) fn message(slug: &str, response: bool) -> String {
    let (what, written) = if response {
        ("answered FEEDBACK NEEDED on", "Their answer")
    } else {
        ("added a note to", "What they wrote")
    };
    format!(
        "Hot Sheet notice: a person {what} {slug}. {written} is their own note on {slug}, \
         attributed to them on the ticket; this notice carries no decision itself. Read the \
         whole ticket before continuing."
    )
}

/// What a newly appended note on a Git ticket asks of delivery (HS2-25TP3N, HS2-A1M4KN).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Notify<'a> {
    /// A human note on a Started ticket: the full routing (live claim, the AI that asked,
    /// the project's primary, a chooser or a start action).
    Route(&'a hotsheet_model::Note),
    /// HS2-A1M4KN: a human note answering an AI's question on an open ticket that is not
    /// Started, such as an orchestration planner's reuse question on a template goal it
    /// never claimed. Only the live session of the AI that asked (`worker`) is told; no
    /// other session, chooser or start action is offered.
    Asker {
        note: &'a hotsheet_model::Note,
        worker: &'a str,
    },
}

impl<'a> Notify<'a> {
    /// The note this notification is about.
    pub(crate) fn note(&self) -> &'a hotsheet_model::Note {
        match self {
            Self::Route(note) | Self::Asker { note, .. } => note,
        }
    }
}

/// Only a newly appended human regular note triggers a notification: on a Started ticket
/// always, and on a Not Started or Backlog ticket only when it answers an AI's question
/// (HS2-A1M4KN). A closed ticket never notifies.
pub(crate) fn note_to_notify(ticket: &Ticket) -> Option<Notify<'_>> {
    note_notify(ticket, ticket.notes.last()?)
}

/// [`note_to_notify`] for one saved note of `ticket`, the newest or not (HS2-XG3RP6).
pub(crate) fn note_notify<'a>(
    ticket: &'a Ticket,
    note: &'a hotsheet_model::Note,
) -> Option<Notify<'a>> {
    let note = Some(note).filter(|note| {
        note.kind == NoteKind::Regular
            && note
                .actor
                .as_ref()
                .is_some_and(|actor| actor.role == AttachmentActorRole::Human)
    })?;
    match ticket.status {
        Status::Started => Some(Notify::Route(note)),
        Status::NotStarted | Status::Backlog => {
            asker(ticket, note).map(|worker| Notify::Asker { note, worker })
        }
        _ => None,
    }
}

/// HS2-A1M4KN: the session of the AI that asked, among those that see this checkout and
/// source; `None` when it has no live session, so nobody else is told.
pub(crate) fn asker_candidate(
    project: &str,
    source: &str,
    worker: &str,
    candidates: impl IntoIterator<Item = Candidate>,
) -> Option<Candidate> {
    let own = candidates
        .into_iter()
        .filter(|candidate| candidate.worker == worker);
    match route(project, source, Some(worker), None, own) {
        Route::Direct(candidate) => Some(candidate),
        Route::Choose(_) | Route::Start => None,
    }
}

/// What a newly appended note on a provider ticket asks of delivery: the provider form of
/// [`Notify`] (HS2-H9Z9KZ, HS2-Z3SBRQ).
#[derive(Debug)]
pub(crate) enum ApiNotify<'a> {
    /// A human note on a Started ticket: the full routing (safe advisory claim, the AI that
    /// asked, the project's primary, a chooser or a start action).
    Route(&'a ApiNote),
    /// HS2-Z3SBRQ: a human note answering an AI's question on a Not Started or Backlog
    /// ticket. Only the live session of the AI that asked (`worker`) is told.
    Asker { note: &'a ApiNote, worker: &'a str },
}

/// The provider-ticket form of [`note_to_notify`]: the newly appended regular note, written by
/// a human, on a Started ticket, or on a Not Started or Backlog ticket when it answers an AI's
/// question (HS2-Z3SBRQ, as HS2-A1M4KN for Git). Providers such as GitHub read comments back
/// without a person's actor, so human authorship comes from the write request
/// (`request_human`) or a stored human actor; an AI author is read from the comment's Hot
/// Sheet metadata. Not Working reports are a separate operation and never notify (HS2-25TP3N).
pub(crate) fn api_note_to_notify(ticket: &ApiTicket, request_human: bool) -> Option<ApiNotify<'_>> {
    let note = ticket.notes.last().filter(|note| {
        note.kind == NoteKind::Regular
            && match note.actor.as_ref() {
                Some(actor) => actor.role == AttachmentActorRole::Human,
                None => request_human,
            }
    })?;
    match ticket.status {
        Status::Started => Some(ApiNotify::Route(note)),
        Status::NotStarted | Status::Backlog => {
            api_asker(ticket, note).map(|worker| ApiNotify::Asker { note, worker })
        }
        _ => None,
    }
}

/// HS2-Z3SBRQ: the provider form of [`asker`]: the worker id of the AI that asked the
/// question `note` answers: the request it replies to, else the newest unanswered one (by
/// note order, since provider ids are native comment ids). Only an AI author with an id
/// counts, which a provider records in the comment's Hot Sheet metadata; a request written
/// before that, or by a person, names nobody.
pub(crate) fn api_asker<'a>(ticket: &'a ApiTicket, note: &ApiNote) -> Option<&'a str> {
    let answered = |request: &ApiNote| {
        ticket.notes.iter().any(|reply| {
            reply.id != note.id && reply.response_to.as_deref() == Some(request.id.as_str())
        })
    };
    let request = match note.response_to.as_deref() {
        Some(id) => ticket.notes.iter().find(|request| request.id == id),
        None => ticket.notes.iter().rev().find(|request| {
            request.id != note.id && request.kind == NoteKind::FeedbackNeeded && !answered(request)
        }),
    }?;
    request
        .actor
        .as_ref()
        .filter(|actor| actor.role == AttachmentActorRole::Ai)
        .and_then(|actor| actor.id.as_deref())
}

/// Live terminals whose reported AI session can receive a pushed message, as registry
/// connections (HS2-25TP3N). `live_ids` are the terminals currently alive; `None` trusts the
/// registry, whose lifecycle monitor removes a terminal soon after it exits.
pub(crate) fn push_capable_terminals(
    state: &AppState,
    live_ids: Option<&HashSet<String>>,
) -> Vec<hotsheet_aitools::Connection> {
    state
        .drive_registry
        .lock_or_recover()
        .list()
        .into_iter()
        .filter(|terminal| {
            live_ids.is_none_or(|live| live.contains(&terminal.id))
                && session_messages::adapter(state, &terminal.id).is_some()
        })
        .cloned()
        .collect()
}

/// HS2-H3S7YQ: the terminal a person chose as each project's feedback-primary session, keyed by
/// the checkout root a terminal's registry connection names. The choice lives in memory on this
/// server instance while the chosen terminal lives: it is forgotten when that terminal exits or
/// is killed, and is never persisted, so a restart returns every project to the derived rule.
pub(crate) type PrimaryChoices = Arc<Mutex<std::collections::HashMap<String, String>>>;

/// HS2-DB2FQ2: the primary AI session of each project, the one proactive feedback delivery
/// goes to when no claim names a session: the oldest push-capable live terminal (registry
/// start time, then id). Closing the primary promotes the next oldest and opening another
/// terminal never takes the role (HS2-DB2FQ2). HS2-H3S7YQ: a person's `chosen` terminal for a
/// project takes the role while it is among that project's eligible terminals; once it is not,
/// the derived rule applies again.
pub(crate) fn primary_terminals<'a>(
    terminals: impl IntoIterator<Item = (&'a str, &'a str, u64)>,
    chosen: &std::collections::HashMap<String, String>,
) -> HashSet<String> {
    let mut best: std::collections::HashMap<&str, (u64, &str)> = std::collections::HashMap::new();
    let mut picked: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for (id, project, started_at_ms) in terminals {
        let entry = best.entry(project).or_insert((started_at_ms, id));
        if (started_at_ms, id) < *entry {
            *entry = (started_at_ms, id);
        }
        if chosen.get(project).is_some_and(|choice| choice == id) {
            picked.insert(project, id);
        }
    }
    best.into_iter()
        .map(|(project, (_, id))| picked.get(project).copied().unwrap_or(id).to_string())
        .collect()
}

/// Every live terminal's feedback role (HS2-DB2FQ2, HS2-H3S7YQ).
#[derive(Debug, Default)]
pub(crate) struct FeedbackRoles {
    /// Push-capable live terminals: the only ones that can hold or be given the primary role.
    pub(crate) eligible: HashSet<String>,
    /// Each project's primary terminal.
    pub(crate) primaries: HashSet<String>,
    /// Primaries that hold the role because a person chose them.
    pub(crate) chosen: HashSet<String>,
}

/// The feedback roles of every terminal among `live_ids` (HS2-DB2FQ2); `None` trusts the
/// registry's own lifecycle for liveness.
pub(crate) fn feedback_roles(
    state: &AppState,
    live_ids: Option<&HashSet<String>>,
) -> FeedbackRoles {
    let terminals = push_capable_terminals(state, live_ids);
    let choices = state.feedback_primary_choices.lock_or_recover().clone();
    let primaries = primary_terminals(
        terminals
            .iter()
            .map(|t| (t.id.as_str(), t.project.as_str(), t.started_at_ms)),
        &choices,
    );
    let chosen = terminals
        .iter()
        .filter(|t| {
            primaries.contains(&t.id) && choices.get(&t.project).is_some_and(|id| *id == t.id)
        })
        .map(|t| t.id.clone())
        .collect();
    FeedbackRoles {
        eligible: terminals.into_iter().map(|t| t.id).collect(),
        primaries,
        chosen,
    }
}

/// The terminal a person chose as `project`'s feedback-primary session, if any (HS2-H3S7YQ).
pub(crate) fn chosen_primary(state: &AppState, project: &str) -> Option<String> {
    state
        .feedback_primary_choices
        .lock_or_recover()
        .get(project)
        .cloned()
}

/// Forget a terminal's feedback-primary choice once it exits or is killed, since its id may be
/// reused by a later terminal (HS2-H3S7YQ). Returns whether a choice was removed.
pub(crate) fn forget_primary_choice(state: &AppState, id: &str) -> bool {
    let mut choices = state.feedback_primary_choices.lock_or_recover();
    let before = choices.len();
    choices.retain(|_, chosen| chosen != id);
    choices.len() != before
}

async fn candidates(state: &AppState, checkout: &Checkout, source: &str) -> Vec<Candidate> {
    let project = checkout.root.as_str();
    let live_ids = terminals::try_live_terminal_infos(state)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|terminal| terminal.alive)
        .map(|terminal| terminal.id)
        .collect::<HashSet<_>>();
    let registered = push_capable_terminals(state, Some(&live_ids));
    let mut result = Vec::new();
    for terminal in registered {
        if terminal.project != project {
            continue;
        }
        result.push(Candidate {
            worker: terminals::terminal_worker(state, &terminal.id)
                .await
                .unwrap_or_default(),
            id: terminal.id,
            tool: terminal.tool,
            project: terminal.project,
            source: None,
            channel: Channel::Terminal,
            started_at_ms: terminal.started_at_ms,
        });
    }
    result.extend(state.client_drives.list().into_iter().filter_map(|drive| {
        (drive.project == project
            && drive.source == source
            && drive.actions.iter().any(|action| action == "send_turn"))
        .then(|| Candidate {
            worker: hotsheet_aitools::session_worker_id(&drive.tool, &drive.id),
            id: drive.id,
            tool: drive.tool,
            project: drive.project,
            source: Some(drive.source),
            channel: Channel::Drive,
            started_at_ms: 0,
        })
    }));
    result
}

/// The `code` of the 409 refusing to resend a note whose earlier delivery may have happened
/// (HS2-WKRFD5).
pub(crate) const DELIVERY_UNCERTAIN_CODE: &str = "feedback_delivery_uncertain";

/// The per-note delivery journal under the machine home (HS2-WKRFD5).
fn journal(state: &AppState) -> Journal {
    Journal::at(state.machine_home().join("feedback-deliveries"))
}

fn delivery_recorded(ticket: &Ticket, note_id: &str) -> bool {
    ticket.notes.iter().any(|note| {
        note.kind == NoteKind::Activity && feedback_journal::records_delivery(&note.text, note_id)
    })
}

fn release(state: &AppState, note_id: &str) {
    state
        .feedback_notification_reservations
        .lock_or_recover()
        .remove(note_id);
}

fn write_activity(
    state: &AppState,
    entry: &StoreEntry,
    ticket_id: &Ulid,
    text: String,
) -> Result<(), hotsheet_ticketing::StoreError> {
    let ticket = ops::add_note_with_metadata(
        &entry.store,
        ticket_id,
        Ulid::new(),
        now(),
        NoteKind::Activity,
        ops::NoteMetadataInput {
            kind_explicit: true,
            summary: Some("Notified the AI session of human ticket feedback".into()),
            actor: Some(hotsheet_model::NoteActor {
                role: AttachmentActorRole::System,
                id: None,
                on_behalf_of: None,
            }),
            ..Default::default()
        },
        text,
    )?;
    state.changed_in(entry, "updated", &ticket);
    Ok(())
}

/// Write the activity note a journal entry stands for (HS2-WKRFD5). The caller holds the
/// note's reservation, so no concurrent attempt writes it twice.
fn reconcile_entry(state: &AppState, entry: &StoreEntry, pending: &JournalEntry) {
    let Ok(ticket_id) = Ulid::from_string(&pending.ticket_id) else {
        return;
    };
    let recorded = entry
        .store
        .read_ticket(&ticket_id)
        .is_ok_and(|ticket| delivery_recorded(&ticket, &pending.note_id));
    if let Err(error) = feedback_journal::reconcile(&journal(state), pending, recorded, |text| {
        write_activity(state, entry, &ticket_id, text)
    }) {
        tracing::warn!(%error, note_id = pending.note_id, "reconciling feedback delivery failed");
    }
}

/// Record every journaled delivery of this store that no attempt in this process holds,
/// once a store write has just succeeded (HS2-WKRFD5).
fn reconcile_store(state: &AppState, entry: &StoreEntry) {
    for pending in journal(state).for_store(entry.store.root()) {
        if !state
            .feedback_notification_reservations
            .lock_or_recover()
            .insert(pending.note_id.clone())
        {
            continue;
        }
        reconcile_entry(state, entry, &pending);
        release(state, &pending.note_id);
    }
}

/// Record every journaled delivery of every hosted store (HS2-5TE2TG). A sent entry whose
/// activity note failed was otherwise recorded only on a retry for that note or the next
/// successful delivery to its store, so its ticket could lack the record indefinitely. Run once
/// the server has hosted its stores at startup, and for a store hosted later. Returns how many
/// stores had journaled deliveries.
pub(crate) fn reconcile_hosted_deliveries(state: &AppState) -> usize {
    let journal = journal(state);
    let mut stores = 0;
    for (id, _) in state.host.locations() {
        let Some(entry) = state.host.get(&id) else {
            continue;
        };
        if journal.for_store(entry.store.root()).is_empty() {
            continue;
        }
        stores += 1;
        reconcile_store(state, &entry);
    }
    stores
}

/// Record the journaled deliveries of one store that was just hosted (HS2-5TE2TG).
pub(crate) fn reconcile_hosted_store(state: &AppState, entry: &StoreEntry) {
    if !journal(state).for_store(entry.store.root()).is_empty() {
        reconcile_store(state, entry);
    }
}

/// Admit one delivery of `note_id`, or explain why it was refused. A journal entry left by an
/// earlier attempt (a failed activity write, or a restart mid-send) is reconciled here and
/// never resent (HS2-WKRFD5).
fn reserve(
    state: &AppState,
    entry: &StoreEntry,
    ticket_id: &Ulid,
    note_id: &str,
) -> Result<(), ApiError> {
    let refused = |message: &str| Err(ApiError::new(StatusCode::CONFLICT, message.to_string()));
    let admission = {
        let mut pending = state.feedback_notification_reservations.lock_or_recover();
        if pending.contains(note_id) {
            return refused("feedback notification already delivered or in progress");
        }
        let admission = feedback_journal::admit(&journal(state), note_id, || {
            entry
                .store
                .read_ticket(ticket_id)
                .is_ok_and(|ticket| delivery_recorded(&ticket, note_id))
        });
        if matches!(admission, Admission::Send | Admission::Reconcile(_)) {
            pending.insert(note_id.to_string());
        }
        admission
    };
    match admission {
        Admission::Send => Ok(()),
        Admission::Recorded => refused("feedback notification already delivered or in progress"),
        Admission::Reconcile(pending) => {
            reconcile_entry(state, entry, &pending);
            release(state, note_id);
            match pending.state {
                JournalState::Sent => refused("feedback notification already delivered"),
                JournalState::Sending => Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "feedback notification outcome is uncertain after an interrupted delivery; \
                     it was not resent",
                )
                .with_code(DELIVERY_UNCERTAIN_CODE)),
            }
        }
        Admission::Unreadable => Err(ApiError::new(
            StatusCode::CONFLICT,
            "feedback delivery state is unreadable; the notification was not resent",
        )
        .with_code(DELIVERY_UNCERTAIN_CODE)),
    }
}

/// Journal the intent, run `send`, and record the outcome (HS2-WKRFD5). Without a Git record
/// the send is best-effort (HS2-H9Z9KZ). A failed intent write means nothing is sent; a
/// failed activity write leaves a `sent` entry that refuses resends and is reconciled later.
async fn send_recorded(
    state: &AppState,
    record: Option<(&StoreEntry, Ulid)>,
    note_id: &str,
    connection_id: &str,
    route: Option<String>,
    send: impl std::future::Future<Output = Result<(), ApiError>>,
) -> Result<(), ApiError> {
    let Some((entry, ticket_id)) = record else {
        return send.await;
    };
    let journal = journal(state);
    let mut pending = JournalEntry {
        note_id: note_id.to_string(),
        ticket_id: ticket_id.to_string(),
        store_root: entry.store.root().to_path_buf(),
        connection_id: connection_id.to_string(),
        state: JournalState::Sending,
        route,
    };
    if let Err(error) = journal.write(&pending) {
        tracing::warn!(%error, note_id, "recording feedback delivery intent failed");
        release(state, note_id);
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "could not record the feedback delivery; the AI session was not notified",
        ));
    }
    if let Err(error) = send.await {
        // A leftover entry is later reported as uncertain, never resent.
        if let Err(error) = journal.remove(note_id) {
            tracing::warn!(%error, note_id, "clearing a failed feedback delivery intent failed");
        }
        release(state, note_id);
        return Err(error);
    }
    pending.state = JournalState::Sent;
    if let Err(error) = journal.write(&pending) {
        // The `sending` entry stays, which still refuses a resend.
        tracing::warn!(%error, note_id, "confirming feedback delivery in the journal failed");
    }
    match write_activity(state, entry, &ticket_id, pending.activity_text()) {
        Ok(()) => {
            if let Err(error) = journal.remove(note_id) {
                tracing::warn!(%error, note_id, "clearing a recorded feedback delivery failed");
            }
            release(state, note_id);
            reconcile_store(state, entry);
        }
        Err(error) => {
            // The journal keeps the delivery; a retry or the next successful delivery to this
            // store reconciles it.
            tracing::warn!(%error, note_id, "recording feedback delivery failed");
            release(state, note_id);
        }
    }
    Ok(())
}

/// Send one notification. `record` names the Git store and ticket that receive a durable
/// delivery activity note and duplicate guard; provider tickets pass `None` and are
/// best-effort only (HS2-H9Z9KZ).
async fn deliver(
    state: &AppState,
    record: Option<(&StoreEntry, Ulid)>,
    note_id: &str,
    candidate: Candidate,
    text: String,
    (route, fallback_from): (RouteReason, Option<String>),
) -> Result<Delivery, ApiError> {
    if let Some((entry, ticket_id)) = record {
        reserve(state, entry, &ticket_id, note_id)?;
    }
    let clause = Some(route.clause(&candidate.worker, fallback_from.as_deref()));
    let (tool, worker) = (candidate.tool, candidate.worker);
    let connection_id = candidate.id;
    let result = match candidate.channel {
        Channel::Terminal => {
            let adapter = session_messages::adapter(state, &connection_id);
            send_recorded(state, record, note_id, &connection_id, clause, async move {
                let adapter = adapter.ok_or_else(|| {
                    ApiError::new(StatusCode::NOT_FOUND, "AI session is no longer reachable")
                })?;
                tokio::task::spawn_blocking(move || {
                    adapter.message(&PushMessage::Prompt { text, banner: None })
                })
                .await
                .map_err(|error| {
                    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
                })?
                .map_err(|error| ApiError::new(StatusCode::BAD_GATEWAY, error.to_string()))
                .map(|_| ())
            })
            .await
        }
        Channel::Drive => match state.client_drives.get(&connection_id) {
            Ok(info) if info.busy => {
                let state = state.clone();
                let record = record.map(|(entry, ticket_id)| (entry.clone(), ticket_id));
                let queued_note_id = note_id.to_string();
                let id = connection_id.clone();
                let queued_clause = clause.clone();
                tokio::spawn(async move {
                    let note_id = queued_note_id;
                    let mut events = state.subscribe();
                    loop {
                        let Ok(info) = state.client_drives.get(&id) else {
                            release(&state, &note_id);
                            break;
                        };
                        if !info.busy {
                            // Nothing is journaled while queued: a restart before this point
                            // never sent the turn, so a later retry may send it (HS2-WKRFD5).
                            let send = permissions::send_feedback_turn(
                                state.clone(),
                                id.clone(),
                                text.clone(),
                            );
                            let record = record
                                .as_ref()
                                .map(|(entry, ticket_id)| (entry, *ticket_id));
                            if let Err(error) =
                                send_recorded(&state, record, &note_id, &id, queued_clause, send)
                                    .await
                            {
                                tracing::warn!(?error, note_id, "queued feedback delivery failed");
                                release(&state, &note_id);
                            }
                            break;
                        }
                        match tokio::time::timeout(Duration::from_secs(3600), events.recv()).await {
                            Ok(Ok(event)) if event.kind == "drive_updated" && event.id == id => {}
                            Ok(Ok(_))
                            | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
                            _ => {
                                release(&state, &note_id);
                                break;
                            }
                        }
                    }
                });
                return Ok(Delivery::Queued {
                    note_id: note_id.into(),
                    connection_id,
                    route,
                    tool,
                    worker,
                    fallback_from,
                });
            }
            Ok(_) => {
                let send =
                    permissions::send_feedback_turn(state.clone(), connection_id.clone(), text);
                send_recorded(state, record, note_id, &connection_id, clause, send).await
            }
            Err(error) => {
                release(state, note_id);
                Err(ApiError::new(StatusCode::NOT_FOUND, error.to_string()))
            }
        },
    };
    result.map(|()| Delivery::Sent {
        note_id: note_id.into(),
        connection_id,
        route,
        tool,
        worker,
        fallback_from,
    })
}

/// Called only after the human's note write commits; a delivery failure never rolls back it.
pub(crate) async fn after_human_note(
    state: &AppState,
    checkout: &Checkout,
    source: &str,
    entry: &StoreEntry,
    ticket: &Ticket,
) -> Option<Delivery> {
    let notify = note_to_notify(ticket)?;
    let note_id = notify.note().id.to_string();
    route_human_note(state, checkout, source, entry, ticket, notify)
        .await
        // A refused duplicate cannot happen for a note just written; if it does, nothing is
        // resent and the person may start a session, as before HS2-XG3RP6.
        .unwrap_or(Some(Delivery::Start {
            note_id,
            fallback_from: None,
        }))
}

/// Route one saved human note on a Git ticket (HS2-25TP3N, HS2-XG3RP6). Sessions are
/// preferred in order: the live claim's, the AI that asked, then the ticket's last sessions
/// newest first ([`last_sessions`]); otherwise the project's fallback. A failed send drops that
/// session and routes again among the rest. When the ticket's last session (its newest worker)
/// could not be reached, every fallback outcome names it in `fallback_from`. A delivery the
/// journal refuses (already delivered, or uncertain) is returned as that error and never
/// retried through another session (HS2-WKRFD5).
pub(crate) async fn route_human_note(
    state: &AppState,
    checkout: &Checkout,
    source: &str,
    entry: &StoreEntry,
    ticket: &Ticket,
    notify: Notify<'_>,
) -> Result<Option<Delivery>, ApiError> {
    let note = match notify {
        Notify::Route(note) => note,
        Notify::Asker { note, worker } => {
            let note_id = note.id.to_string();
            let all = candidates(state, checkout, source).await;
            let candidate = asker_candidate(&checkout.root, source, worker, all);
            let text = message(&ticket.slug, note.response_to.is_some());
            let Some(candidate) = candidate else {
                return Ok(None);
            };
            return match deliver(
                state,
                Some((entry, ticket.id)),
                &note_id,
                candidate,
                text,
                (RouteReason::Asker, None),
            )
            .await
            {
                Ok(delivery) => Ok(Some(delivery)),
                Err(error) if error.status == StatusCode::CONFLICT => Err(error),
                Err(error) => {
                    // The note stays; the AI reads it when it next reads the ticket.
                    tracing::warn!(?error, note_id, "asking AI session unreachable");
                    Ok(None)
                }
            };
        }
    };
    let note_id = note.id.to_string();
    let text = message(&ticket.slug, note.response_to.is_some());
    let chosen = chosen_primary(state, &checkout.root);
    let live_claim = (!ops::claim_available(ticket, &now()))
        .then_some(ticket.claimed_by.as_deref())
        .flatten();
    let last = last_sessions(ticket);
    let preferred = live_claim
        .map(|worker| (worker, RouteReason::LiveClaim))
        .into_iter()
        // HS2-N5BDE4: the AI that asked, such as an orchestration planner waiting on a goal
        // ticket's question.
        .chain(asker(ticket, note).map(|worker| (worker, RouteReason::Asker)))
        // HS2-XG3RP6: the session that last worked the ticket, when it released its claim.
        .chain(
            last.iter()
                .map(|worker| (*worker, RouteReason::LastSession)),
        )
        .collect::<Vec<_>>();
    let mut remaining = candidates(state, checkout, source).await;
    loop {
        let (route, reason) = routed(
            &checkout.root,
            source,
            &preferred,
            chosen.as_deref(),
            remaining.clone(),
        );
        let receiving = match &route {
            Route::Direct(candidate) => Some(candidate.worker.as_str()),
            _ => None,
        };
        let fallback_from = fallback_from(reason, &last, receiving);
        let candidate = match route {
            Route::Direct(candidate) => candidate,
            Route::Choose(candidates) => {
                return Ok(Some(Delivery::Choose {
                    note_id,
                    sessions: candidates.iter().map(choice).collect(),
                    fallback_from,
                }));
            }
            Route::Start => {
                return Ok(Some(Delivery::Start {
                    note_id,
                    fallback_from,
                }));
            }
        };
        let reason = reason.unwrap_or(RouteReason::OnlySession);
        match deliver(
            state,
            Some((entry, ticket.id)),
            &note_id,
            candidate.clone(),
            text.clone(),
            (reason, fallback_from.clone()),
        )
        .await
        {
            Ok(delivery) => return Ok(Some(delivery)),
            // A refused duplicate is never retried elsewhere (HS2-WKRFD5).
            Err(error) if error.status == StatusCode::CONFLICT => return Err(error),
            Err(error) => {
                tracing::warn!(?error, note_id, ?reason, "feedback session unreachable");
                remaining.retain(|other| other.id != candidate.id);
            }
        }
    }
}

/// HS2-XG3RP6: the ticket's last session (its newest worker) when a fallback received the note
/// instead; `None` when the note reached a preferred session, or the ticket has no AI records.
fn fallback_from(
    reason: Option<RouteReason>,
    last: &[&str],
    receiving: Option<&str>,
) -> Option<String> {
    let newest = *last.first()?;
    match reason {
        Some(RouteReason::LiveClaim | RouteReason::Asker | RouteReason::LastSession) => None,
        _ if receiving == Some(newest) => None,
        _ => Some(newest.to_string()),
    }
}

/// HS2-H9Z9KZ: route a human note (including a FEEDBACK NEEDED answer) on a provider ticket. The claimed
/// session comes from a safe advisory claim (Jira), else the AI that asked (HS2-Z3SBRQ);
/// otherwise one reachable session, a human choice, or Start, exactly as for Git. On a Not
/// Started or Backlog ticket only the asker's live session is told. Nothing is persisted, and a failed send reports
/// [`Delivery::NotShared`] so the client can say the AI was not told immediately.
pub(crate) async fn after_provider_note(
    state: &AppState,
    checkout: &Checkout,
    source: &str,
    ticket: &ApiTicket,
    request_human: bool,
) -> Option<Delivery> {
    let (note, asker_only) = match api_note_to_notify(ticket, request_human)? {
        ApiNotify::Route(note) => (note, None),
        ApiNotify::Asker { note, worker } => (note, Some(worker)),
    };
    let note_id = note.id.clone();
    let text = message(&ticket.slug, note.response_to.is_some());
    let all = candidates(state, checkout, source).await;
    // HS2-Z3SBRQ: an answer on a ticket that is not Started goes only to the AI that asked;
    // with no live session of it nobody is told (the note reaches it at its next read).
    if let Some(worker) = asker_only {
        let candidate = asker_candidate(&checkout.root, source, worker, all)?;
        return Some(
            deliver(
                state,
                None,
                &note_id,
                candidate,
                text,
                (RouteReason::Asker, None),
            )
            .await
            .unwrap_or(Delivery::NotShared { note_id }),
        );
    }
    let chosen = chosen_primary(state, &checkout.root);
    let (state_for_claim, checkout_id, claim_source, native_id) = (
        state.clone(),
        checkout.id.clone(),
        source.to_string(),
        ticket.native_id.clone(),
    );
    let advisory = tokio::task::spawn_blocking(move || {
        crate::provider_advisory_claims::safe_claim_worker(
            &state_for_claim,
            &checkout_id,
            &claim_source,
            &native_id,
        )
    })
    .await
    .ok()
    .flatten();
    // HS2-Z3SBRQ: without a safe claim, the answer goes back to the AI that asked, as
    // HS2-N5BDE4 does for Git tickets.
    let preferred = match advisory.as_deref() {
        Some(worker) => vec![(worker, RouteReason::LiveClaim)],
        None => api_asker(ticket, note)
            .map(|worker| (worker, RouteReason::Asker))
            .into_iter()
            .collect(),
    };
    let reason_or_only =
        |reason: Option<RouteReason>| (reason.unwrap_or(RouteReason::OnlySession), None);
    Some(
        match routed(
            &checkout.root,
            source,
            &preferred,
            chosen.as_deref(),
            all.clone(),
        ) {
            (Route::Direct(candidate), reason) => {
                match deliver(
                    state,
                    None,
                    &note_id,
                    candidate.clone(),
                    text.clone(),
                    reason_or_only(reason),
                )
                .await
                {
                    Ok(delivery) => delivery,
                    Err(error) => {
                        tracing::warn!(?error, note_id, "provider feedback session unreachable");
                        let remaining = all
                            .into_iter()
                            .filter(|other| other.id != candidate.id)
                            .collect::<Vec<_>>();
                        match routed(&checkout.root, source, &[], chosen.as_deref(), remaining) {
                            (Route::Direct(next), reason) => {
                                deliver(state, None, &note_id, next, text, reason_or_only(reason))
                                    .await
                                    .unwrap_or(Delivery::NotShared { note_id })
                            }
                            _ => Delivery::NotShared { note_id },
                        }
                    }
                }
            }
            (Route::Choose(candidates), _) => Delivery::Choose {
                note_id,
                sessions: candidates.iter().map(choice).collect(),
                fallback_from: None,
            },
            (Route::Start, _) => Delivery::Start {
                note_id,
                fallback_from: None,
            },
        },
    )
}

#[derive(Deserialize)]
pub(crate) struct ChooseSessionReq {
    /// The session the person picked. HS2-XG3RP6: absent asks the server to route the saved
    /// note itself, exactly as a note saved through the checkout PATCH is routed; a headless
    /// note written straight to the store (`hotsheet-cli edit --note` by a person) uses this.
    #[serde(default)]
    pub(crate) connection_id: Option<String>,
}

/// Explicit human fallback after a note was saved and no unique session could be selected,
/// or (with no `connection_id`) the automatic routing of a note saved without the server.
pub(crate) async fn choose_feedback_session(
    State(state): State<AppState>,
    Path((reference, id, note_id)): Path<(String, String, String)>,
    Json(request): Json<ChooseSessionReq>,
) -> Result<Json<Delivery>, ApiError> {
    let (checkout, _) = checkout_settings(&state, &reference)?;
    let (source, native_id) = checkout_ticket_owner(&state, &reference, &id)?;
    // A human regular note on a Started ticket, read from the ticket's own source.
    let human_note = |kind: NoteKind, role: Option<AttachmentActorRole>| {
        kind == NoteKind::Regular && role == Some(AttachmentActorRole::Human)
    };
    let (slug, response, record, connection_id) = if source.is_native_store() {
        let entry = state
            .hosted_source(&source)
            .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "ticket source is not hosted"))?;
        let ticket = entry
            .resolve(&native_id)?
            .ok_or_else(|| ApiError::not_found(&native_id))?;
        let note = ticket
            .notes
            .iter()
            .find(|note| note.id.to_string() == note_id)
            .filter(|note| human_note(note.kind, note.actor.as_ref().map(|actor| actor.role)))
            .ok_or_else(|| ApiError::not_found(&note_id))?;
        let Some(connection_id) = request.connection_id.as_deref() else {
            // HS2-XG3RP6: route the saved note automatically, with the same rules as a note
            // the server saved itself; a note that notifies nobody is refused.
            let notify = note_notify(&ticket, note).ok_or_else(|| {
                ApiError::new(
                    StatusCode::CONFLICT,
                    "this note does not notify an AI session: the ticket is not Started and \
                     the note answers no AI's question",
                )
            })?;
            let delivery = route_human_note(
                &state,
                &checkout,
                &source.connection_id,
                &entry,
                &ticket,
                notify,
            )
            .await?;
            return delivery.map(Json).ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "the AI that asked has no live session; it reads the note at its next read",
                )
            });
        };
        if ticket.status != Status::Started {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "ticket is no longer Started",
            ));
        }
        let response = note.response_to.is_some();
        (
            ticket.slug.clone(),
            response,
            Some((entry, ticket.id)),
            connection_id.to_string(),
        )
    } else {
        // HS2-H9Z9KZ: provider tickets are delivered best-effort, without a durable record.
        let provider = crate::routes::providers::provider_for(&state, &source.connection_id)?;
        let lookup = native_id.clone();
        let ticket = tokio::task::spawn_blocking(move || provider.get(&lookup))
            .await
            .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
            .map_err(crate::routes::providers::provider_transfer_error)?;
        let note = ticket
            .notes
            .iter()
            .find(|note| note.id == note_id)
            // Comments read back without an actor are accepted; the client only offers the
            // chooser for a note its human user just saved.
            .filter(|note| {
                note.kind == NoteKind::Regular
                    && note
                        .actor
                        .as_ref()
                        .is_none_or(|actor| actor.role == AttachmentActorRole::Human)
            })
            .ok_or_else(|| ApiError::not_found(&note_id))?;
        if ticket.status != Status::Started {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "ticket is no longer Started",
            ));
        }
        let connection_id = request.connection_id.clone().ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "connection_id is required for a provider ticket's note",
            )
        })?;
        (
            ticket.slug.clone(),
            note.response_to.is_some(),
            None,
            connection_id,
        )
    };
    let candidate = candidates(&state, &checkout, &source.connection_id)
        .await
        .into_iter()
        .find(|candidate| candidate.id == connection_id)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "session is not reachable in this project and source",
            )
        })?;
    let text = message(&slug, response);
    let record = record
        .as_ref()
        .map(|(entry, ticket_id)| (entry, *ticket_id));
    Ok(Json(
        deliver(
            &state,
            record,
            &note_id,
            candidate,
            text,
            (RouteReason::PersonChose, None),
        )
        .await?,
    ))
}

/// HS2-N5BDE4: the worker id of the AI that asked the question a human note answers:
/// the feedback request the note replies to, else the newest unanswered one. Only an AI
/// author with an id counts; a person's own request names nobody.
pub(crate) fn asker<'a>(ticket: &'a Ticket, note: &hotsheet_model::Note) -> Option<&'a str> {
    let answered = |request: &hotsheet_model::Note| {
        ticket
            .notes
            .iter()
            .any(|reply| reply.id != note.id && reply.response_to == Some(request.id))
    };
    let request = match note.response_to {
        Some(id) => ticket.notes.iter().find(|request| request.id == id),
        None => ticket
            .notes
            .iter()
            .filter(|request| {
                request.id != note.id
                    && request.kind == NoteKind::FeedbackNeeded
                    && !answered(request)
            })
            .max_by_key(|request| request.id),
    }?;
    request
        .actor
        .as_ref()
        .filter(|actor| actor.role == AttachmentActorRole::Ai)
        .and_then(|actor| actor.id.as_deref())
}

/// Select only connections that can see this exact checkout and source. A live claim wins;
/// without it, one reachable session is safe to use and ambiguity stays with the human.
pub(crate) fn route(
    project: &str,
    source: &str,
    live_claim_worker: Option<&str>,
    chosen_primary: Option<&str>,
    candidates: impl IntoIterator<Item = Candidate>,
) -> Route {
    let preferred = live_claim_worker
        .map(|worker| (worker, RouteReason::LiveClaim))
        .into_iter()
        .collect::<Vec<_>>();
    routed(project, source, &preferred, chosen_primary, candidates).0
}

/// [`route`] with an ordered list of preferred workers and the reason the chosen session was
/// picked (HS2-XG3RP6). The first preferred worker with a scoped session wins (the live claim,
/// then the AI that asked, then the ticket's last sessions newest first); otherwise the
/// project's fallback applies: the only session, the chosen or derived primary terminal, a
/// chooser among drives, or Start. The reason is `None` for a chooser or Start.
pub(crate) fn routed(
    project: &str,
    source: &str,
    preferred: &[(&str, RouteReason)],
    chosen_primary: Option<&str>,
    candidates: impl IntoIterator<Item = Candidate>,
) -> (Route, Option<RouteReason>) {
    let mut scoped = candidates
        .into_iter()
        .filter(|candidate| {
            candidate.project == project
                && candidate
                    .source
                    .as_deref()
                    .is_none_or(|candidate_source| candidate_source == source)
        })
        .collect::<Vec<_>>();
    scoped.sort_by(|left, right| left.id.cmp(&right.id));
    for (worker, reason) in preferred {
        if let Some(candidate) = scoped.iter().find(|candidate| candidate.worker == *worker) {
            return (Route::Direct(candidate.clone()), Some(*reason));
        }
    }
    match scoped.len() {
        0 => (Route::Start, None),
        1 => (
            Route::Direct(scoped.remove(0)),
            Some(RouteReason::OnlySession),
        ),
        // HS2-DB2FQ2: no claim names a session, so the project's primary (the terminal a
        // person chose, HS2-H3S7YQ, else the oldest push-capable terminal, see
        // [`primary_terminals`]) receives it. Only client-owned drives with no terminal still
        // ask the human to choose.
        _ => {
            let terminals = || {
                scoped
                    .iter()
                    .filter(|candidate| candidate.channel == Channel::Terminal)
            };
            if let Some(chosen) = terminals()
                .find(|candidate| chosen_primary.is_some_and(|chosen| candidate.id == chosen))
            {
                return (
                    Route::Direct(chosen.clone()),
                    Some(RouteReason::ChosenPrimary),
                );
            }
            match terminals().min_by(|left, right| {
                (left.started_at_ms, &left.id).cmp(&(right.started_at_ms, &right.id))
            }) {
                Some(primary) => (Route::Direct(primary.clone()), Some(RouteReason::Primary)),
                None => (Route::Choose(scoped), None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-KNRRCF: the pushed wake-up says it comes from Hot Sheet, carries no decision,
    /// and names the ticket whose note is the person's answer, for an answer and for a
    /// plain note alike.
    #[test]
    fn hs2_knrrcf_the_wake_up_names_hot_sheet_and_the_persons_note() {
        let answer = message("HS-7", true);
        assert_eq!(
            answer,
            "Hot Sheet notice: a person answered FEEDBACK NEEDED on HS-7. Their answer is \
             their own note on HS-7, attributed to them on the ticket; this notice carries no \
             decision itself. Read the whole ticket before continuing."
        );
        let note = message("HS-7", false);
        assert_eq!(
            note,
            "Hot Sheet notice: a person added a note to HS-7. What they wrote is their own \
             note on HS-7, attributed to them on the ticket; this notice carries no decision \
             itself. Read the whole ticket before continuing."
        );
        for text in [&answer, &note] {
            assert!(text.starts_with("Hot Sheet notice: a person "));
            assert_eq!(text.matches("HS-7").count(), 2, "{text}");
            // It never speaks for the person or as the user.
            assert!(
                !text.contains("approve") && !text.contains("A human"),
                "{text}"
            );
            assert!(text.chars().count() < 300);
        }
        assert_ne!(message("HS-7", true), message("HS-8", true));
    }

    /// HS2-5MCAKY: a chooser entry carries the session's claim worker, so the client can name
    /// the ticket it works; a candidate with no worker omits the field.
    #[test]
    fn hs2_5mcaky_a_session_choice_carries_its_worker() {
        let mut claimed = candidate("drive-1", "/work/demo", Some("git"));
        claimed.worker = "codex-worker".to_owned();
        let mut idle = candidate("drive-2", "/work/demo", Some("git"));
        idle.worker.clear();
        let delivery = Delivery::Choose {
            note_id: "NOTE1".to_owned(),
            sessions: vec![choice(&claimed), choice(&idle)],
            fallback_from: None,
        };
        let json = serde_json::to_value(&delivery).expect("serializes");
        assert_eq!(json["status"], "choose");
        assert_eq!(json["sessions"][0]["id"], "drive-1");
        assert_eq!(json["sessions"][0]["worker"], "codex-worker");
        assert!(json["sessions"][1].get("worker").is_none());
    }

    /// HS2-N5BDE4: an answer names the AI that asked: the request it replies to, else
    /// the newest unanswered one; a person's request or an answered one names nobody.
    #[test]
    fn hs2_n5bde4_an_answer_goes_back_to_the_ai_that_asked() {
        use hotsheet_model::{Note, NoteActor};
        let note = |id: u128, kind: NoteKind, actor: Option<(AttachmentActorRole, &str)>| Note {
            id: Ulid::from(id),
            kind,
            actor: actor.map(|(role, id)| NoteActor {
                role,
                id: Some(id.into()),
                on_behalf_of: None,
            }),
            kind_explicit: true,
            created_at: "2026-01-01T00:00:00Z".into(),
            edited_at: "2026-01-01T00:00:00Z".into(),
            summary: None,
            confidence: None,
            feedback_for: None,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            text: String::new(),
        };
        let asked = note(
            1,
            NoteKind::FeedbackNeeded,
            Some((AttachmentActorRole::Ai, "claude-planner")),
        );
        let mut ticket = Ticket {
            notes: vec![asked.clone()],
            ..Ticket::default()
        };
        let mut answer = note(
            2,
            NoteKind::Regular,
            Some((AttachmentActorRole::Human, "maintainer")),
        );
        ticket.notes.push(answer.clone());
        assert_eq!(asker(&ticket, &answer), Some("claude-planner"));
        answer.response_to = Some(asked.id);
        ticket.notes[1] = answer.clone();
        assert_eq!(asker(&ticket, &answer), Some("claude-planner"));
        // Already answered by an earlier reply: a later plain note names nobody.
        let later = note(
            3,
            NoteKind::Regular,
            Some((AttachmentActorRole::Human, "maintainer")),
        );
        ticket.notes.push(later.clone());
        assert_eq!(asker(&ticket, &later), None);
        // A person's own question names nobody.
        let own = Ticket {
            notes: vec![
                note(
                    1,
                    NoteKind::FeedbackNeeded,
                    Some((AttachmentActorRole::Human, "maintainer")),
                ),
                note(2, NoteKind::Regular, None),
            ],
            ..Ticket::default()
        };
        assert_eq!(asker(&own, &own.notes[1]), None);
        // With no live claim, the asker's terminal is chosen over the primary.
        let planner = Candidate {
            worker: "claude-planner".into(),
            started_at_ms: 20,
            ..candidate("planner", "/project", None)
        };
        let primary = Candidate {
            started_at_ms: 10,
            ..candidate("primary", "/project", None)
        };
        assert_eq!(
            route(
                "/project",
                "source",
                asker(&ticket, &answer),
                Some("primary"),
                [primary, planner.clone()]
            ),
            Route::Direct(planner)
        );
    }

    /// HS2-A1M4KN: a person's answer to an AI's question notifies on a Not Started or
    /// Backlog ticket too, but only the AI that asked; a Started ticket keeps the full
    /// routing for any human note; a closed ticket, an AI's own note, a person's own
    /// question and an already answered one notify nobody.
    #[test]
    fn hs2_a1m4kn_an_answer_on_an_unstarted_ticket_goes_only_to_the_asker() {
        use hotsheet_model::{Note, NoteActor};
        let note = |id: u128, kind: NoteKind, actor: Option<(AttachmentActorRole, &str)>| Note {
            id: Ulid::from(id),
            kind,
            actor: actor.map(|(role, id)| NoteActor {
                role,
                id: Some(id.into()),
                on_behalf_of: None,
            }),
            kind_explicit: true,
            created_at: "2026-01-01T00:00:00Z".into(),
            edited_at: "2026-01-01T00:00:00Z".into(),
            summary: None,
            confidence: None,
            feedback_for: None,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            text: String::new(),
        };
        let person = Some((AttachmentActorRole::Human, "maintainer"));
        let planner = Some((AttachmentActorRole::Ai, "claude-planner"));
        let asked = note(1, NoteKind::FeedbackNeeded, planner);
        let mut reply = note(2, NoteKind::Regular, person);
        reply.response_to = Some(asked.id);
        let plain = note(2, NoteKind::Regular, person);
        let ticket = |status: Status, notes: Vec<Note>| Ticket {
            status,
            notes,
            ..Ticket::default()
        };
        // Who is told, per status, for an answer replying to the planner's question.
        for (status, expected) in [
            (Status::NotStarted, Some("asker")),
            (Status::Backlog, Some("asker")),
            (Status::Started, Some("route")),
            (Status::Completed, None),
            (Status::Verified, None),
            (Status::Archive, None),
            (Status::Deleted, None),
            (Status::Moved, None),
        ] {
            for answer in [&reply, &plain] {
                let ticket = ticket(status, vec![asked.clone(), answer.clone()]);
                let got = note_to_notify(&ticket);
                match expected {
                    Some("asker") => assert_eq!(
                        got,
                        Some(Notify::Asker {
                            note: &ticket.notes[1],
                            worker: "claude-planner"
                        }),
                        "{status:?}"
                    ),
                    Some(_) => assert_eq!(got, Some(Notify::Route(&ticket.notes[1])), "{status:?}"),
                    None => assert_eq!(got, None, "{status:?}"),
                }
            }
        }
        // Not Started without an AI's open question: nothing, as before HS2-A1M4KN.
        for notes in [
            vec![plain.clone()],
            vec![note(1, NoteKind::FeedbackNeeded, person), plain.clone()],
            vec![
                asked.clone(),
                reply.clone(),
                note(3, NoteKind::Regular, person),
            ],
            vec![asked.clone(), note(2, NoteKind::Regular, planner)],
            vec![asked.clone(), note(2, NoteKind::Regular, None)],
            vec![asked.clone(), note(2, NoteKind::Activity, person)],
            vec![],
        ] {
            let unstarted = ticket(Status::NotStarted, notes);
            assert_eq!(note_to_notify(&unstarted), None, "{:?}", unstarted.notes);
        }
        // Repeated answers: the first reply to a question reaches the asker; once it is
        // answered, a later plain note does not, but a reply naming it still does.
        let mut answered = ticket(Status::NotStarted, vec![asked.clone(), reply.clone()]);
        let mut later = note(3, NoteKind::Regular, person);
        answered.notes.push(later.clone());
        assert_eq!(note_to_notify(&answered), None);
        later.response_to = Some(asked.id);
        answered.notes[2] = later;
        assert!(matches!(
            note_to_notify(&answered),
            Some(Notify::Asker {
                worker: "claude-planner",
                ..
            })
        ));
        // A Started ticket with a person's plain note and no question routes as before.
        let started = ticket(Status::Started, vec![plain.clone()]);
        assert_eq!(
            note_to_notify(&started),
            Some(Notify::Route(&started.notes[0]))
        );

        // Only the asker's own session in this checkout and source receives it.
        let own = Candidate {
            worker: "claude-planner".into(),
            started_at_ms: 20,
            ..candidate("planner", "/project", None)
        };
        let primary = Candidate {
            started_at_ms: 10,
            ..candidate("primary", "/project", None)
        };
        let elsewhere = Candidate {
            worker: "claude-planner".into(),
            ..candidate("elsewhere", "/other", None)
        };
        assert_eq!(
            asker_candidate(
                "/project",
                "source",
                "claude-planner",
                [primary.clone(), elsewhere.clone(), own.clone()]
            ),
            Some(own)
        );
        // Its session gone: neither the primary nor a chooser nor a start action.
        assert_eq!(
            asker_candidate(
                "/project",
                "source",
                "claude-planner",
                [primary.clone(), elsewhere]
            ),
            None
        );
        assert_eq!(
            asker_candidate("/project", "source", "claude-planner", []),
            None
        );
        // A drive of the asker on another source of the project does not see the ticket.
        let drive = Candidate {
            worker: "claude-planner".into(),
            ..candidate("drive", "/project", Some("other-source"))
        };
        assert_eq!(
            asker_candidate("/project", "source", "claude-planner", [primary, drive]),
            None
        );
    }

    fn candidate(id: &str, project: &str, source: Option<&str>) -> Candidate {
        Candidate {
            id: id.into(),
            tool: "codex".into(),
            worker: format!("codex-{id}"),
            project: project.into(),
            source: source.map(str::to_string),
            channel: if source.is_some() {
                Channel::Drive
            } else {
                Channel::Terminal
            },
            started_at_ms: 0,
        }
    }

    #[test]
    fn hs2_db2fq2_primary_is_the_oldest_terminal_per_project_across_open_close_reopen() {
        let no_choice = std::collections::HashMap::new();
        // One terminal: it is the primary.
        assert_eq!(
            primary_terminals([("b", "/p", 20)], &no_choice),
            HashSet::from(["b".to_string()])
        );
        // A newer terminal opens: the older one stays primary.
        assert_eq!(
            primary_terminals([("b", "/p", 20), ("c", "/p", 30)], &no_choice),
            HashSet::from(["b".to_string()])
        );
        // The primary closes: the remaining terminal is promoted.
        assert_eq!(
            primary_terminals([("c", "/p", 30)], &no_choice),
            HashSet::from(["c".to_string()])
        );
        // A reopened terminal is newer, so the promoted primary keeps the role.
        assert_eq!(
            primary_terminals([("c", "/p", 30), ("b2", "/p", 40)], &no_choice),
            HashSet::from(["c".to_string()])
        );
        // Equal start times break by id, and projects never share a primary.
        assert_eq!(
            primary_terminals(
                [("z", "/p", 5), ("a", "/p", 5), ("q", "/other", 99)],
                &no_choice
            ),
            HashSet::from(["a".to_string(), "q".to_string()])
        );
        // No notes at all: nothing.
        assert!(primary_terminals([], &no_choice).is_empty());
        assert_eq!(
            primary_terminals([("n", "/p", 1)], &no_choice),
            HashSet::from(["n".to_string()])
        );
    }

    /// HS2-H3S7YQ: the selection rule across choose, the chosen terminal exiting, choosing again,
    /// clearing, and two projects with their own choices.
    #[test]
    fn hs2_h3s7yq_a_chosen_terminal_holds_the_primary_until_it_leaves_or_is_cleared() {
        let set = |ids: &[&str]| {
            ids.iter()
                .map(|id| (*id).to_string())
                .collect::<HashSet<_>>()
        };
        let mut choices = std::collections::HashMap::new();
        let two = [("old", "/p", 10), ("new", "/p", 20)];
        // Nothing chosen: the oldest terminal is primary.
        assert_eq!(primary_terminals(two, &choices), set(&["old"]));
        // Choose the newer terminal: it takes the role.
        choices.insert("/p".to_string(), "new".to_string());
        assert_eq!(primary_terminals(two, &choices), set(&["new"]));
        // A third, newer terminal opens: the choice keeps the role.
        assert_eq!(
            primary_terminals(
                [("old", "/p", 10), ("new", "/p", 20), ("third", "/p", 30)],
                &choices
            ),
            set(&["new"])
        );
        // The chosen terminal exits (it is no longer eligible): the derived rule takes over even
        // before its choice is forgotten.
        assert_eq!(
            primary_terminals([("old", "/p", 10), ("third", "/p", 30)], &choices),
            set(&["old"])
        );
        // Choose again: a different terminal.
        choices.insert("/p".to_string(), "third".to_string());
        assert_eq!(
            primary_terminals([("old", "/p", 10), ("third", "/p", 30)], &choices),
            set(&["third"])
        );
        // Clear: back to the oldest.
        choices.remove("/p");
        assert_eq!(
            primary_terminals([("old", "/p", 10), ("third", "/p", 30)], &choices),
            set(&["old"])
        );
        // Two projects: each choice applies only to its own project, and a choice naming another
        // project's terminal never moves the role across projects.
        choices.insert("/p".to_string(), "p-new".to_string());
        choices.insert("/q".to_string(), "p-old".to_string());
        assert_eq!(
            primary_terminals(
                [
                    ("p-old", "/p", 1),
                    ("p-new", "/p", 2),
                    ("q-old", "/q", 1),
                    ("q-new", "/q", 2)
                ],
                &choices
            ),
            set(&["p-new", "q-old"])
        );
        // No notes at all: nothing.with the chosen id: the choice applies again.
        assert!(primary_terminals([], &choices).is_empty());
        assert_eq!(
            primary_terminals([("p-new", "/p", 5)], &choices),
            set(&["p-new"])
        );
    }

    /// HS2-H3S7YQ: routing sends feedback to the chosen terminal, a live claim still wins, a
    /// failed chosen terminal falls back to the oldest, and a stale choice is ignored.
    #[test]
    fn hs2_h3s7yq_routing_prefers_the_chosen_terminal_after_the_claim() {
        let at = |id: &str, started_at_ms: u64| Candidate {
            started_at_ms,
            ..candidate(id, "/project", None)
        };
        let (old, new) = (at("old", 10), at("new", 20));
        let both = [old.clone(), new.clone()];
        assert_eq!(
            route("/project", "source", None, Some("new"), both.clone()),
            Route::Direct(new.clone())
        );
        // A live claim names its own session over the chosen primary.
        assert_eq!(
            route(
                "/project",
                "source",
                Some("codex-old"),
                Some("new"),
                both.clone()
            ),
            Route::Direct(old.clone())
        );
        // The chosen terminal was dropped after a failed delivery: the oldest remains.
        assert_eq!(
            route("/project", "source", None, Some("new"), [old.clone()]),
            Route::Direct(old.clone())
        );
        // A choice naming no candidate (exited, or another project's terminal) is ignored.
        assert_eq!(
            route("/project", "source", None, Some("gone"), both),
            Route::Direct(old)
        );
    }

    fn provider_ticket(
        status: Status,
        kind: NoteKind,
        role: Option<AttachmentActorRole>,
    ) -> ApiTicket {
        let at = hotsheet_model::Timestamp::new("2026-11-03T00:00:00Z");
        let mut model = Ticket::new(
            Ulid::new(),
            "ENG-9",
            "Synthetic",
            "task",
            at.clone(),
            at.clone(),
        );
        model.status = status;
        model.notes.push(hotsheet_model::Note {
            id: Ulid::new(),
            kind,
            kind_explicit: true,
            created_at: at.clone(),
            edited_at: at,
            summary: None,
            confidence: None,
            feedback_for: None,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: role.map(|role| hotsheet_model::NoteActor {
                role,
                id: None,
                on_behalf_of: None,
            }),
            text: "Synthetic note".into(),
        });
        ApiTicket::from(&model)
    }

    /// HS2-Z3SBRQ: one note of a test thread: its kind, its author (role and id), and the
    /// earlier note it replies to.
    type ThreadNote<'a> = (
        NoteKind,
        Option<(AttachmentActorRole, Option<&'a str>)>,
        Option<usize>,
    );

    /// HS2-Z3SBRQ: a provider ticket whose notes are [`ThreadNote`]s.
    fn provider_thread(status: Status, notes: &[ThreadNote<'_>]) -> ApiTicket {
        let at = hotsheet_model::Timestamp::new("2026-11-03T00:00:00Z");
        let mut model = Ticket::new(
            Ulid::new(),
            "ENG-9",
            "Synthetic",
            "task",
            at.clone(),
            at.clone(),
        );
        model.status = status;
        let ids: Vec<Ulid> = (0..notes.len())
            .map(|n| Ulid::from(n as u128 + 1))
            .collect();
        for (n, (kind, author, reply)) in notes.iter().enumerate() {
            model.notes.push(hotsheet_model::Note {
                id: ids[n],
                kind: *kind,
                kind_explicit: true,
                created_at: at.clone(),
                edited_at: at.clone(),
                summary: None,
                confidence: None,
                feedback_for: None,
                feedback_request: *kind == NoteKind::FeedbackNeeded,
                response_to: reply.map(|reply| ids[reply]),
                ai_feedback: None,
                human_edited: false,
                actor: author.map(|(role, id)| hotsheet_model::NoteActor {
                    role,
                    id: id.map(Into::into),
                    on_behalf_of: None,
                }),
                text: "Synthetic note".into(),
            });
        }
        ApiTicket::from(&model)
    }

    fn provider_routing(
        ticket: &ApiTicket,
        request_human: bool,
    ) -> Option<(&'static str, Option<&str>)> {
        api_note_to_notify(ticket, request_human).map(|notify| match notify {
            ApiNotify::Route(note) => ("route", api_asker(ticket, note)),
            ApiNotify::Asker { worker, .. } => ("asker", Some(worker)),
        })
    }

    /// HS2-Z3SBRQ: a person's answer on a provider ticket goes back to the AI that asked, as
    /// HS2-A1M4KN / HS2-N5BDE4 do for Git: across the status matrix, for a reply and a plain
    /// note, repeated and interleaved questions, and requests that name nobody.
    #[test]
    fn hs2_z3sbrq_a_provider_answer_goes_to_the_ai_that_asked() {
        use AttachmentActorRole::{Ai, Human};
        let planner = Some((Ai, Some("claude-planner")));
        let person = Some((Human, None));
        // A reply to the planner's question, and a plain note after it, per status.
        for (status, expected) in [
            (Status::Started, Some("route")),
            (Status::NotStarted, Some("asker")),
            (Status::Backlog, Some("asker")),
            (Status::Completed, None),
            (Status::Verified, None),
            (Status::Archive, None),
            (Status::Deleted, None),
            (Status::Moved, None),
        ] {
            for reply in [Some(0), None] {
                let ticket = provider_thread(
                    status,
                    &[
                        (NoteKind::FeedbackNeeded, planner, None),
                        (NoteKind::Regular, person, reply),
                    ],
                );
                let routed = provider_routing(&ticket, true);
                assert_eq!(
                    routed.map(|(kind, _)| kind),
                    expected,
                    "{status:?} {reply:?}"
                );
                if expected.is_some() {
                    assert_eq!(routed.unwrap().1, Some("claude-planner"), "{status:?}");
                }
            }
        }
        // GitHub-style read-back: the answer has no stored actor; the request decides.
        let actorless = provider_thread(
            Status::NotStarted,
            &[
                (NoteKind::FeedbackNeeded, planner, None),
                (NoteKind::Regular, None, Some(0)),
            ],
        );
        assert_eq!(
            provider_routing(&actorless, true),
            Some(("asker", Some("claude-planner")))
        );
        assert_eq!(provider_routing(&actorless, false), None);
        // An AI's own note, or an activity, never notifies.
        for last in [
            (NoteKind::Regular, planner, Some(0)),
            (NoteKind::Activity, person, None),
        ] {
            let ticket = provider_thread(
                Status::NotStarted,
                &[(NoteKind::FeedbackNeeded, planner, None), last],
            );
            assert_eq!(provider_routing(&ticket, true), None);
        }
        // Requests that name nobody: a person's, an AI's without an id, or one written before
        // the author was recorded (no actor). Not Started: nobody; Started: the usual route.
        for request in [person, Some((Ai, None)), None] {
            let ticket = provider_thread(
                Status::NotStarted,
                &[
                    (NoteKind::FeedbackNeeded, request, None),
                    (NoteKind::Regular, person, Some(0)),
                ],
            );
            assert_eq!(provider_routing(&ticket, true), None, "{request:?}");
            let started = provider_thread(
                Status::Started,
                &[
                    (NoteKind::FeedbackNeeded, request, None),
                    (NoteKind::Regular, person, Some(0)),
                ],
            );
            assert_eq!(provider_routing(&started, true), Some(("route", None)));
        }
        // Repeated: once answered, a later plain note names nobody...
        let answered = provider_thread(
            Status::NotStarted,
            &[
                (NoteKind::FeedbackNeeded, planner, None),
                (NoteKind::Regular, person, Some(0)),
                (NoteKind::Regular, person, None),
            ],
        );
        assert_eq!(provider_routing(&answered, true), None);
        // ...until another AI asks again: the newest unanswered question wins, by order.
        let interleaved = provider_thread(
            Status::Backlog,
            &[
                (
                    NoteKind::FeedbackNeeded,
                    Some((Ai, Some("codex-old"))),
                    None,
                ),
                (NoteKind::FeedbackNeeded, planner, None),
                (NoteKind::Regular, person, None),
            ],
        );
        assert_eq!(
            provider_routing(&interleaved, true),
            Some(("asker", Some("claude-planner")))
        );
        // A reply names its own request even when a newer one is open.
        let named = provider_thread(
            Status::Backlog,
            &[
                (
                    NoteKind::FeedbackNeeded,
                    Some((Ai, Some("codex-old"))),
                    None,
                ),
                (NoteKind::FeedbackNeeded, planner, None),
                (NoteKind::Regular, person, Some(0)),
            ],
        );
        assert_eq!(
            provider_routing(&named, true),
            Some(("asker", Some("codex-old")))
        );
        // No notes at all: nothing.
        assert_eq!(
            provider_routing(&provider_thread(Status::NotStarted, &[]), true),
            None
        );
    }

    #[test]
    fn hs2_h9z9kz_provider_trigger_matches_the_git_human_note_rule() {
        use AttachmentActorRole::{Ai, Human};
        // (status, kind, stored actor, request was human, notifies)
        let cases = [
            (Status::Started, NoteKind::Regular, Some(Human), false, true),
            (Status::Started, NoteKind::Regular, Some(Ai), true, false),
            // GitHub-style read-back: no stored actor, so the write request decides.
            (Status::Started, NoteKind::Regular, None, true, true),
            (Status::Started, NoteKind::Regular, None, false, false),
            (
                Status::Started,
                NoteKind::Activity,
                Some(Human),
                true,
                false,
            ),
            (
                Status::Completed,
                NoteKind::Regular,
                Some(Human),
                true,
                false,
            ),
            (Status::NotStarted, NoteKind::Regular, None, true, false),
        ];
        for (status, kind, role, request_human, expected) in cases {
            let ticket = provider_ticket(status, kind, role);
            assert_eq!(
                api_note_to_notify(&ticket, request_human).is_some(),
                expected,
                "{status:?} {kind:?} {role:?} {request_human}"
            );
        }
    }

    /// A synthetic Started ticket in a fresh Git store, with a state rooted at `home`.
    fn journaled_state(dir: &std::path::Path) -> (AppState, StoreEntry, Ulid) {
        let store = hotsheet_ticketing::FsStore::init_git(
            dir.join("t.hs2"),
            &hotsheet_ticketing::StoreMetadata::new("HS"),
        )
        .unwrap();
        let at = hotsheet_model::Timestamp::new("2026-11-15T00:00:00Z");
        let mut ticket = Ticket::new(Ulid::new(), "HS-1", "Synthetic", "task", at.clone(), at);
        ticket.status = Status::Started;
        store.write_ticket(&ticket).unwrap();
        let state = AppState::new(store, "test-secret".into())
            .unwrap()
            .with_machine_home(dir.join("home"));
        let entry = state.default_entry();
        (state, entry, ticket.id)
    }

    /// HS2-5TE2TG: a restart records every journaled delivery of a hosted store without any
    /// retry or later delivery: a sent entry as notified, a mid-send entry as uncertain. An
    /// entry of a store this server does not host waits for that store, and a second pass
    /// changes nothing. Synthetic tickets only.
    #[test]
    fn hs2_5te2tg_startup_records_journaled_deliveries_of_hosted_stores_once() {
        let dir = tempfile::tempdir().unwrap();
        let (state, entry, ticket_id) = journaled_state(dir.path());
        let journal = journal(&state);
        let (sent, sending, elsewhere) = (
            Ulid::new().to_string(),
            Ulid::new().to_string(),
            Ulid::new().to_string(),
        );
        for (note, state_now, root) in [
            (&sent, JournalState::Sent, entry.store.root().to_path_buf()),
            (
                &sending,
                JournalState::Sending,
                entry.store.root().to_path_buf(),
            ),
            (
                &elsewhere,
                JournalState::Sent,
                dir.path().join("not-hosted.hs2"),
            ),
        ] {
            journal
                .write(&JournalEntry {
                    note_id: note.clone(),
                    ticket_id: ticket_id.to_string(),
                    store_root: root,
                    connection_id: "drive-1".into(),
                    state: state_now,
                    route: None,
                })
                .unwrap();
        }
        // The server restarts: nothing retries these notes and nothing else is delivered.
        let restarted = state.clone().with_machine_home(dir.path().join("home"));
        restarted
            .feedback_notification_reservations
            .lock_or_recover()
            .clear();
        assert_eq!(restarted.reconcile_feedback_deliveries(), 1);
        let ticket = entry.store.read_ticket(&ticket_id).unwrap();
        assert!(delivery_recorded(&ticket, &sent));
        assert!(delivery_recorded(&ticket, &sending));
        assert!(journal.read(&sent).unwrap().is_none());
        assert!(journal.read(&sending).unwrap().is_none());
        // The unhosted store's entry stays for when that store is hosted.
        assert!(journal.read(&elsewhere).unwrap().is_some());
        // A second pass has nothing left to do and writes no duplicate note.
        let notes = ticket.notes.len();
        assert_eq!(restarted.reconcile_feedback_deliveries(), 0);
        assert_eq!(
            entry.store.read_ticket(&ticket_id).unwrap().notes.len(),
            notes
        );
    }

    #[tokio::test]
    async fn hs2_wkrfd5_queued_turns_journal_only_when_sent_and_a_restart_while_queued_resends() {
        let dir = tempfile::tempdir().unwrap();
        let (state, entry, ticket_id) = journaled_state(dir.path());
        let note = Ulid::new().to_string();
        let journal_file = dir
            .path()
            .join("home/feedback-deliveries")
            .join(format!("{note}.json"));
        // Queued behind a busy drive: only the in-memory reservation exists.
        reserve(&state, &entry, &ticket_id, &note).unwrap();
        assert!(!journal_file.exists(), "nothing is journaled while queued");
        assert_eq!(
            reserve(&state, &entry, &ticket_id, &note)
                .unwrap_err()
                .status,
            StatusCode::CONFLICT
        );
        // The server restarts while the turn is queued: it was never sent, so it may be.
        let restarted = state.clone().with_machine_home(dir.path().join("home"));
        restarted
            .feedback_notification_reservations
            .lock_or_recover()
            .clear();
        reserve(&restarted, &entry, &ticket_id, &note).unwrap();
        // The drive becomes idle but the turn fails: no journal, no reservation, retry allowed.
        let failed = send_recorded(
            &restarted,
            Some((&entry, ticket_id)),
            &note,
            "drive-1",
            None,
            async {
                assert!(
                    journal_file.exists(),
                    "the intent is journaled before the send"
                );
                Err(ApiError::new(StatusCode::BAD_GATEWAY, "drive went away"))
            },
        )
        .await;
        assert!(failed.is_err());
        assert!(!journal_file.exists());
        reserve(&restarted, &entry, &ticket_id, &note).unwrap();
        // The turn is sent and recorded: the journal is cleared and resends are refused.
        send_recorded(
            &restarted,
            Some((&entry, ticket_id)),
            &note,
            "drive-1",
            None,
            async { Ok(()) },
        )
        .await
        .unwrap();
        assert!(!journal_file.exists());
        let ticket = entry.store.read_ticket(&ticket_id).unwrap();
        assert!(delivery_recorded(&ticket, &note));
        assert_eq!(
            reserve(&restarted, &entry, &ticket_id, &note)
                .unwrap_err()
                .status,
            StatusCode::CONFLICT
        );
    }

    #[cfg(unix)] // The write failure is injected through Unix directory permissions.
    #[tokio::test]
    async fn hs2_wkrfd5_an_unwritable_journal_sends_nothing() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let (state, entry, ticket_id) = journaled_state(dir.path());
        // A readable but read-only journal directory: admission works, every intent write fails.
        let journal_dir = dir.path().join("home/feedback-deliveries");
        std::fs::create_dir_all(&journal_dir).unwrap();
        std::fs::set_permissions(&journal_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let note = Ulid::new().to_string();
        reserve(&state, &entry, &ticket_id, &note).unwrap();
        let sent = std::sync::atomic::AtomicBool::new(false);
        let result = send_recorded(
            &state,
            Some((&entry, ticket_id)),
            &note,
            "session-1",
            None,
            async {
                sent.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
        )
        .await;
        assert_eq!(result.unwrap_err().status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!sent.load(std::sync::atomic::Ordering::SeqCst));
        // The reservation is released, so a later attempt (once the journal works) may send.
        std::fs::set_permissions(&journal_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        reserve(&state, &entry, &ticket_id, &note).unwrap();
    }

    #[test]
    fn hs2_h9z9kz_not_shared_is_a_distinct_wire_status() {
        assert_eq!(
            serde_json::to_value(Delivery::NotShared {
                note_id: "n".into()
            })
            .unwrap(),
            serde_json::json!({"status": "not_shared", "note_id": "n"})
        );
    }

    #[test]
    fn hs2_25tp3n_claim_precedes_fallback_and_is_not_inferred_from_claim_count() {
        let sessions = [
            candidate("one", "/project", None),
            candidate("two", "/project", None),
        ];
        assert_eq!(
            route(
                "/project",
                "source",
                Some("codex-two"),
                None,
                sessions.clone()
            ),
            Route::Direct(sessions[1].clone())
        );
        // HS2-DB2FQ2: without a live claim the deterministic primary receives it.
        assert_eq!(
            route("/project", "source", None, None, sessions.clone()),
            Route::Direct(sessions[0].clone())
        );
        assert_eq!(
            route(
                "/project",
                "source",
                Some("stale-worker"),
                None,
                sessions.clone()
            ),
            Route::Direct(sessions[0].clone())
        );
    }

    #[test]
    fn hs2_db2fq2_routing_follows_the_primary_across_open_close_reopen() {
        let at = |id: &str, started_at_ms: u64| Candidate {
            started_at_ms,
            ..candidate(id, "/project", None)
        };
        let (first, second, reopened) = (at("z-first", 10), at("a-second", 20), at("m-reopen", 30));
        // Two terminals: the older one is primary even though its id sorts later.
        assert_eq!(
            route(
                "/project",
                "source",
                None,
                None,
                [second.clone(), first.clone()]
            ),
            Route::Direct(first.clone())
        );
        // A claim still names its own waiting session over the primary.
        assert_eq!(
            route(
                "/project",
                "source",
                Some("codex-a-second"),
                None,
                [first.clone(), second.clone()]
            ),
            Route::Direct(second.clone())
        );
        // The primary closes (or its delivery failed and it was dropped): the next is promoted.
        assert_eq!(
            route("/project", "source", None, None, [second.clone()]),
            Route::Direct(second.clone())
        );
        // A reopened terminal is newer, so the promoted primary keeps the role.
        assert_eq!(
            route(
                "/project",
                "source",
                None,
                None,
                [reopened.clone(), second.clone()]
            ),
            Route::Direct(second.clone())
        );
        // Every terminal closed: start a session.
        assert_eq!(route("/project", "source", None, None, []), Route::Start);
        // Several client-owned drives with no terminal still ask the human.
        let drives = [
            candidate("drive-1", "/project", Some("source")),
            candidate("drive-2", "/project", Some("source")),
        ];
        assert_eq!(
            route("/project", "source", None, None, drives.clone()),
            Route::Choose(drives.to_vec())
        );
        // A terminal beside a drive is the primary.
        assert_eq!(
            route(
                "/project",
                "source",
                None,
                None,
                [drives[0].clone(), reopened.clone()]
            ),
            Route::Direct(reopened)
        );
    }

    #[test]
    fn hs2_25tp3n_scope_and_empty_refill_never_cross_a_project_or_source() {
        let foreign = candidate("foreign", "/other", None);
        let wrong_source = candidate("wrong-source", "/project", Some("another-source"));
        assert_eq!(
            route(
                "/project",
                "source",
                Some("codex-foreign"),
                None,
                [foreign, wrong_source]
            ),
            Route::Start
        );
        let ours = candidate("ours", "/project", Some("source"));
        assert_eq!(
            route("/project", "source", None, None, [ours.clone()]),
            Route::Direct(ours)
        );
    }

    /// A note for the HS2-XG3RP6 matrices: `id` orders it in time against claim events.
    fn xg_note(
        id: u128,
        kind: NoteKind,
        actor: Option<(AttachmentActorRole, &str)>,
    ) -> hotsheet_model::Note {
        hotsheet_model::Note {
            id: Ulid::from(id),
            kind,
            actor: actor.map(|(role, id)| hotsheet_model::NoteActor {
                role,
                id: (!id.is_empty()).then(|| id.into()),
                on_behalf_of: None,
            }),
            kind_explicit: true,
            created_at: "2026-01-01T00:00:00Z".into(),
            edited_at: "2026-01-01T00:00:00Z".into(),
            summary: None,
            confidence: None,
            feedback_for: None,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            text: String::new(),
        }
    }

    fn xg_event(
        id: u128,
        kind: hotsheet_model::ClaimEventKind,
        worker: &str,
    ) -> hotsheet_model::ClaimEvent {
        hotsheet_model::ClaimEvent {
            id: Ulid::from(id),
            kind,
            worker: worker.into(),
            at: hotsheet_model::Timestamp::default(),
            lease_expires_at: None,
            eta_at: None,
            worker_label: None,
            host: None,
            reason: None,
            holder: None,
        }
    }

    /// HS2-XG3RP6: the ticket's last sessions are its workers newest first, read from claim
    /// history (claim, renew, release) and AI-authored notes, ordered by their write-time ULIDs
    /// across both records; a person's and Hot Sheet's records, AI notes without an id and blank
    /// workers never count, and a worker appears once at its newest record.
    #[test]
    fn hs2_xg3rp6_last_sessions_rank_claims_and_ai_notes_newest_first() {
        use hotsheet_model::ClaimEventKind::{Claim, Release, Renew};
        let ai = AttachmentActorRole::Ai;
        let person = AttachmentActorRole::Human;
        let system = AttachmentActorRole::System;
        // Empty ticket: nobody.
        assert!(last_sessions(&Ticket::default()).is_empty());
        // Claim then release by one worker: that worker.
        let mut ticket = Ticket {
            claim_history: vec![
                xg_event(1, Claim, "claude-a"),
                xg_event(2, Release, "claude-a"),
            ],
            ..Ticket::default()
        };
        assert_eq!(last_sessions(&ticket), ["claude-a"]);
        // A second worker claims, renews and releases later: it is newest.
        ticket.claim_history.extend([
            xg_event(5, Claim, "codex-b"),
            xg_event(6, Renew, "codex-b"),
            xg_event(7, Release, "codex-b"),
        ]);
        assert_eq!(last_sessions(&ticket), ["codex-b", "claude-a"]);
        // An AI note written after both (interleaved record kinds): its writer is newest.
        ticket
            .notes
            .push(xg_note(8, NoteKind::Activity, Some((ai, "claude-a"))));
        assert_eq!(last_sessions(&ticket), ["claude-a", "codex-b"]);
        // A person's note, Hot Sheet's own note, an AI note with no id, and a blank worker
        // never move the ranking, even when newer.
        ticket.notes.extend([
            xg_note(9, NoteKind::Regular, Some((person, "maintainer"))),
            xg_note(
                10,
                NoteKind::Activity,
                Some((system, "hotsheet-automation")),
            ),
            xg_note(11, NoteKind::Regular, Some((ai, ""))),
            xg_note(12, NoteKind::Regular, None),
        ]);
        ticket.claim_history.push(xg_event(13, Release, "  "));
        assert_eq!(last_sessions(&ticket), ["claude-a", "codex-b"]);
        // Records out of order in the file still rank by time.
        ticket
            .claim_history
            .insert(0, xg_event(20, Claim, "codex-b"));
        assert_eq!(last_sessions(&ticket), ["codex-b", "claude-a"]);
        // Only notes, no claim history: the AI writers, newest first.
        let notes_only = Ticket {
            notes: vec![
                xg_note(1, NoteKind::FeedbackNeeded, Some((ai, "planner"))),
                xg_note(2, NoteKind::Regular, Some((ai, "worker"))),
            ],
            ..Ticket::default()
        };
        assert_eq!(last_sessions(&notes_only), ["worker", "planner"]);
    }

    /// HS2-XG3RP6: routing prefers the live claim, then the AI that asked, then the ticket's
    /// last sessions newest first, and only then the project's fallback (only session, chosen
    /// or derived primary, chooser, Start), reporting why the session was picked.
    #[test]
    fn hs2_xg3rp6_routed_precedence_and_reasons() {
        let session = |id: &str, worker: &str, started_at_ms: u64| Candidate {
            worker: worker.into(),
            started_at_ms,
            ..candidate(id, "/project", None)
        };
        let primary = session("primary", "claude-primary", 1);
        let older = session("older", "claude-older", 5);
        let last = session("last", "claude-last", 9);
        let all = vec![primary.clone(), older.clone(), last.clone()];
        let ranked = [
            ("claude-last", RouteReason::LastSession),
            ("claude-older", RouteReason::LastSession),
        ];
        // The last session wins over the primary.
        assert_eq!(
            routed("/project", "source", &ranked, None, all.clone()),
            (Route::Direct(last.clone()), Some(RouteReason::LastSession))
        );
        // Several candidates: the newest live one wins; with the newest gone, the next.
        assert_eq!(
            routed(
                "/project",
                "source",
                &ranked,
                None,
                [primary.clone(), older.clone()]
            ),
            (Route::Direct(older.clone()), Some(RouteReason::LastSession))
        );
        // A live claim and the asker come first, in that order.
        let mut preferred = vec![
            ("claude-primary", RouteReason::LiveClaim),
            ("claude-older", RouteReason::Asker),
        ];
        preferred.extend(ranked);
        assert_eq!(
            routed("/project", "source", &preferred, None, all.clone()),
            (Route::Direct(primary.clone()), Some(RouteReason::LiveClaim))
        );
        assert_eq!(
            routed("/project", "source", &preferred[1..], None, all.clone()),
            (Route::Direct(older.clone()), Some(RouteReason::Asker))
        );
        // No ticket session is live: the existing fallback, with its own reason.
        let others = vec![primary.clone(), session("new", "claude-new", 20)];
        assert_eq!(
            routed("/project", "source", &ranked, None, others.clone()),
            (Route::Direct(primary.clone()), Some(RouteReason::Primary))
        );
        assert_eq!(
            routed("/project", "source", &ranked, Some("new"), others.clone()),
            (
                Route::Direct(others[1].clone()),
                Some(RouteReason::ChosenPrimary)
            )
        );
        assert_eq!(
            routed("/project", "source", &ranked, None, [primary.clone()]),
            (
                Route::Direct(primary.clone()),
                Some(RouteReason::OnlySession)
            )
        );
        assert_eq!(
            routed("/project", "source", &ranked, None, []),
            (Route::Start, None)
        );
        let drives = [
            candidate("drive-1", "/project", Some("source")),
            candidate("drive-2", "/project", Some("source")),
        ];
        assert_eq!(
            routed("/project", "source", &ranked, None, drives.clone()),
            (Route::Choose(drives.to_vec()), None)
        );
        // A last session in another project never counts.
        let elsewhere = Candidate {
            worker: "claude-last".into(),
            ..candidate("elsewhere", "/other", None)
        };
        assert_eq!(
            routed(
                "/project",
                "source",
                &ranked,
                None,
                [primary.clone(), elsewhere]
            ),
            (Route::Direct(primary), Some(RouteReason::OnlySession))
        );
    }

    /// HS2-XG3RP6: a fallback outcome names the ticket's last session that could not be
    /// reached; a preferred session, a ticket without AI records, or a fallback that happens
    /// to be the last session names nobody.
    #[test]
    fn hs2_xg3rp6_fallback_names_the_unreachable_last_session() {
        let last = ["claude-last", "claude-older"];
        for reason in [
            RouteReason::LiveClaim,
            RouteReason::Asker,
            RouteReason::LastSession,
        ] {
            assert_eq!(
                fallback_from(Some(reason), &last, Some("x")),
                None,
                "{reason:?}"
            );
        }
        for reason in [
            Some(RouteReason::Primary),
            Some(RouteReason::ChosenPrimary),
            Some(RouteReason::OnlySession),
            None,
        ] {
            assert_eq!(
                fallback_from(reason, &last, Some("claude-primary")),
                Some("claude-last".to_string()),
                "{reason:?}"
            );
            assert_eq!(fallback_from(reason, &[], Some("claude-primary")), None);
        }
        assert_eq!(fallback_from(None, &last, None), Some("claude-last".into()));
        assert_eq!(
            fallback_from(Some(RouteReason::OnlySession), &last, Some("claude-last")),
            None
        );
    }

    /// HS2-XG3RP6: the wire shape names the route, tool, worker and any fallback; the activity
    /// clause says why the session received the note and when the last session was gone.
    #[test]
    fn hs2_xg3rp6_delivery_names_its_target_and_route() {
        let sent = Delivery::Sent {
            note_id: "N".into(),
            connection_id: "term-2".into(),
            route: RouteReason::LastSession,
            tool: "claude".into(),
            worker: "claude-last".into(),
            fallback_from: None,
        };
        let json = serde_json::to_value(&sent).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"status": "sent", "note_id": "N", "connection_id": "term-2",
                "route": "last_session", "tool": "claude", "worker": "claude-last"})
        );
        let fallback = Delivery::Queued {
            note_id: "N".into(),
            connection_id: "drive-1".into(),
            route: RouteReason::Primary,
            tool: "codex".into(),
            worker: String::new(),
            fallback_from: Some("claude-last".into()),
        };
        let json = serde_json::to_value(&fallback).unwrap();
        assert_eq!(json["status"], "queued");
        assert_eq!(json["route"], "primary");
        assert_eq!(json["fallback_from"], "claude-last");
        assert!(json.get("worker").is_none());
        let start = serde_json::to_value(Delivery::Start {
            note_id: "N".into(),
            fallback_from: Some("claude-last".into()),
        })
        .unwrap();
        assert_eq!(start["fallback_from"], "claude-last");
        assert!(
            serde_json::to_value(Delivery::Start {
                note_id: "N".into(),
                fallback_from: None
            })
            .unwrap()
            .get("fallback_from")
            .is_none()
        );
        assert_eq!(
            RouteReason::LastSession.clause("claude-last", None),
            "the ticket's last session, worker claude-last"
        );
        assert_eq!(
            RouteReason::Primary.clause("claude-primary", Some("claude-last")),
            "the project's primary feedback session; the ticket's last session, worker \
             claude-last, is not connected"
        );
        assert_eq!(
            RouteReason::LiveClaim.clause("", None),
            "the ticket's live claim"
        );
        assert_eq!(
            RouteReason::Asker.clause("p", None),
            "the AI that asked, worker p"
        );
        assert_eq!(
            RouteReason::ChosenPrimary.clause("x", None),
            "the project's chosen feedback session"
        );
        assert_eq!(
            RouteReason::OnlySession.clause("x", None),
            "the only session in the project"
        );
        assert_eq!(
            RouteReason::PersonChose.clause("x", None),
            "chosen by the person"
        );
    }

    /// HS2-XG3RP6: `note_notify` classifies any saved note of the ticket, not only the newest,
    /// with the same rules as [`note_to_notify`].
    #[test]
    fn hs2_xg3rp6_note_notify_classifies_an_earlier_note() {
        let person = Some((AttachmentActorRole::Human, "maintainer"));
        let ai = Some((AttachmentActorRole::Ai, "claude-a"));
        let ticket = Ticket {
            status: Status::Started,
            notes: vec![
                xg_note(1, NoteKind::Regular, person),
                xg_note(2, NoteKind::Regular, ai),
            ],
            ..Ticket::default()
        };
        assert_eq!(note_to_notify(&ticket), None, "the newest note is the AI's");
        assert_eq!(
            note_notify(&ticket, &ticket.notes[0]),
            Some(Notify::Route(&ticket.notes[0]))
        );
        assert_eq!(note_notify(&ticket, &ticket.notes[1]), None);
        let closed = Ticket {
            status: Status::Completed,
            ..ticket.clone()
        };
        assert_eq!(note_notify(&closed, &closed.notes[0]), None);
    }
}
