//! Automation rules for new tickets (HS2-RTPZFT, `docs/39-automation-rules.md`).
//!
//! Every new ticket in one of a project's Git stores is offered to the project's enabled
//! automation rules, in order, however it was created. "New" follows automatic grouping
//! (`docs/35` §35.8): a server write's `created` event, or an external write the watcher reports
//! for a ticket created within [`auto_group::NEW_TICKET_WINDOW`]. New tickets are coalesced per
//! store for [`auto_group::COALESCE`], and each ticket is considered at most once per server run,
//! so the rules' own writes never trigger them again.
//!
//! A `triage` rule runs one private AI turn per burst for the tickets its search matches, on the
//! rule's AI tool or the project's ordered tools with their backups, within
//! [`auto_group::TURN_LIMIT`]. The usable changes in the reply are written as the system actor
//! [`AUTOMATION_ACTOR`], with a note naming the rule and each change. A later rule sees an earlier
//! rule's changes.
//!
//! A `session` rule starts an AI session with its saved AI command for each matching new ticket
//! (HS2-DFC0T3): the session claims that ticket and receives the command's prompt, through the
//! same provider order, claim fence and failure notes as a manual AI command run. Only the first
//! matching session rule starts a session for a ticket. A `terminal` rule opens the session in a
//! new, visible AI terminal instead of the background (HS2-NEHY0F,
//! [`crate::routes::ticket_terminals`]). The built-in grouping rule stays in
//! [`crate::auto_group`].

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

use hotsheet_model::{Status, Ulid};
use hotsheet_ticketing::automation::{
    AutomationRule, RuleAction, SessionMode, TRIAGE_BATCH_LIMIT, TriageChange, TriageTicket,
    category_keys, parse_triage_reply, rule_matches, triage_note, triage_prompt,
};
use hotsheet_ticketing::groups::GroupRegistry;
use hotsheet_ticketing::{Settings, ops};
use tokio::sync::broadcast::error::RecvError;

use crate::AppState;
use crate::auto_group::{
    COALESCE, NEW_TICKET_WINDOW, PrivateTurn, TURN_LIMIT, run_private_turn, try_ordered_tools,
};

/// The system actor recorded on automation rule changes and notes.
pub const AUTOMATION_ACTOR: &str = "hotsheet-automation";

/// One triage turn's request.
pub struct TriageRequest<'a> {
    pub project_root: &'a Path,
    pub store_root: &'a Path,
    pub settings: &'a Settings,
    pub rule: &'a AutomationRule,
    pub prompt: &'a str,
    pub tickets: &'a [TriageTicket],
    pub categories: &'a [String],
}

/// Runs one private triage turn and returns the assistant's text; injectable for tests.
pub type Ask = Arc<dyn Fn(&TriageRequest<'_>) -> Result<String, String> + Send + Sync>;

/// One session rule's request to start an AI session for a new ticket (HS2-DFC0T3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequest {
    /// The checkout the ticket belongs to.
    pub reference: String,
    pub rule_id: String,
    pub rule_name: String,
    pub command_id: String,
    pub command_title: String,
    /// The qualified ticket id, `<connection>:<native>`.
    pub ticket_id: String,
    pub ticket_slug: String,
    pub tool: Option<String>,
    pub prompt: String,
    /// Open the session in a new, visible AI terminal rather than the background
    /// (HS2-NEHY0F).
    pub terminal: bool,
}

/// Starts one AI session; injectable for tests. It must not block: the default spawns the
/// delivery on the server's runtime and records its outcome on the ticket.
pub type Launch = Arc<dyn Fn(SessionRequest) + Send + Sync>;

struct Engine {
    ask: Ask,
    launch: Launch,
}

/// Start the subscriber with the project's AI tools. The handle keeps the bus task.
pub fn spawn_automation(state: AppState) -> tokio::task::JoinHandle<()> {
    let asking = state.clone();
    let launching = state.clone();
    let runtime = tokio::runtime::Handle::current();
    spawn_automation_with(
        state,
        Arc::new(move |request: &TriageRequest<'_>| ask_tools(&asking, request)),
        Arc::new(move |request: SessionRequest| {
            let state = launching.clone();
            runtime.spawn(async move { start_session(&state, request).await });
        }),
    )
}

/// Start the subscriber with a given `ask` and `launch` (tests pass scripted ones).
pub fn spawn_automation_with(
    state: AppState,
    ask: Ask,
    launch: Launch,
) -> tokio::task::JoinHandle<()> {
    let mut events = state.subscribe();
    let (queued, pending) = mpsc::channel::<(String, String)>();
    let worker = state.clone();
    let engine = Engine { ask, launch };
    std::thread::Builder::new()
        .name("hotsheet-automation".into())
        .spawn(move || work(&worker, &pending, &engine))
        .expect("spawn the automation rules worker");
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if (event.kind == "created" || event.kind == "changed")
                        && !event.id.is_empty()
                        && queued.send((event.store, event.id)).is_err()
                    {
                        break;
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "automation rules fell behind the change bus");
                }
                Err(RecvError::Closed) => break,
            }
        }
    })
}

/// Gather new tickets per store and run the rules on each store's batch once it has been quiet
/// for [`COALESCE`]. Blocks on the channel while nothing is pending, so an idle server does no
/// work.
fn work(state: &AppState, pending: &mpsc::Receiver<(String, String)>, engine: &Engine) {
    let mut considered: HashSet<(String, Ulid)> = HashSet::new();
    let mut batches: BTreeMap<String, (Instant, Vec<Ulid>)> = BTreeMap::new();
    loop {
        let next = batches.values().map(|(due, _)| *due).min();
        let received = match next {
            None => pending.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(due) => pending.recv_timeout(due.saturating_duration_since(Instant::now())),
        };
        match received {
            Ok((store, id)) => {
                let Ok(id) = id.parse::<Ulid>() else { continue };
                if considered.insert((store.clone(), id)) {
                    let batch = batches
                        .entry(store)
                        .or_insert_with(|| (Instant::now(), Vec::new()));
                    batch.0 = Instant::now() + COALESCE;
                    batch.1.push(id);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        let due: Vec<String> = batches
            .iter()
            .filter(|(_, (at, _))| *at <= now)
            .map(|(store, _)| store.clone())
            .collect();
        for store in due {
            if let Some((_, ids)) = batches.remove(&store) {
                run_rules(state, &store, &ids, engine);
            }
        }
    }
}

/// Whether a ticket is a new, live ticket (any group).
pub(crate) fn is_new(ticket: &hotsheet_model::Ticket, now: time::OffsetDateTime) -> bool {
    if matches!(ticket.status, Status::Deleted | Status::Moved) {
        return false;
    }
    let Some(created) = ticket.created_at.instant() else {
        return false;
    };
    let age = now - created;
    // A minute of clock skew between clones is still "new".
    age >= -time::Duration::minutes(1)
        && age <= time::Duration::try_from(NEW_TICKET_WINDOW).unwrap_or(time::Duration::ZERO)
}

/// The registered checkout that owns a store: its id, code root and settings.
fn checkout_for(state: &AppState, store_root: &Path) -> Option<(String, PathBuf, Settings)> {
    let checkouts = state.checkout_registry.list().ok()?;
    checkouts
        .into_iter()
        .find(|checkout| {
            checkout
                .stores
                .iter()
                .any(|root| crate::watcher::same_path(Path::new(root), store_root))
        })
        .map(|checkout| {
            let settings = checkout.settings();
            (checkout.id, PathBuf::from(&checkout.root), settings)
        })
}

/// Run every enabled rule, in order, on one store's batch of new tickets.
fn run_rules(state: &AppState, store_id: &str, ids: &[Ulid], engine: &Engine) {
    let Some(entry) = state.host.get(store_id) else {
        return;
    };
    let store_root = entry.store.root().to_path_buf();
    let Some((reference, project_root, settings)) = checkout_for(state, &store_root) else {
        return;
    };
    let rules = match settings.automation_rules() {
        Ok(rules) => rules,
        Err(error) => {
            tracing::warn!(%error, "automation rules are invalid; skipping");
            return;
        }
    };
    if !rules.iter().any(|rule| rule.enabled) {
        return;
    }
    let categories = category_keys(settings.get_effective("categories").ok().flatten().as_ref());
    let group_names = GroupRegistry::for_checkout(&project_root).names().ok();
    // Only the first matching session rule starts a session for a ticket.
    let mut sessions: HashSet<Ulid> = HashSet::new();
    for rule in rules.iter().filter(|rule| rule.enabled) {
        // Re-read per rule, so a later rule sees an earlier rule's changes.
        let now = time::OffsetDateTime::now_utc();
        let matched: Vec<hotsheet_model::Ticket> = ids
            .iter()
            .filter_map(|id| entry.store.read_ticket(id).ok())
            .filter(|ticket| is_new(ticket, now))
            .filter(|ticket| rule_matches(rule, ticket, now, group_names.as_ref()))
            .collect();
        let instructions = match &rule.action {
            RuleAction::Triage { instructions } => instructions,
            RuleAction::Session { command_id, mode } => {
                for ticket in matched {
                    if sessions.insert(ticket.id) {
                        session_rule(
                            state,
                            &entry,
                            engine,
                            SessionRule {
                                reference: &reference,
                                settings: &settings,
                                rule,
                                command_id,
                                mode: *mode,
                            },
                            &ticket,
                        );
                    }
                }
                continue;
            }
        };
        let ask = &engine.ask;
        for chunk in matched.chunks(TRIAGE_BATCH_LIMIT) {
            let tickets: Vec<TriageTicket> = chunk.iter().map(TriageTicket::from_ticket).collect();
            let prompt = triage_prompt(rule, instructions, &tickets, &categories);
            let reply = match ask(&TriageRequest {
                project_root: &project_root,
                store_root: &store_root,
                settings: &settings,
                rule,
                prompt: &prompt,
                tickets: &tickets,
                categories: &categories,
            }) {
                Ok(reply) => reply,
                Err(error) => {
                    tracing::info!(%error, rule = %rule.id, tickets = tickets.len(), "automation rule skipped");
                    break;
                }
            };
            let changes = match parse_triage_reply(&reply, &tickets, &categories) {
                Ok(changes) => changes,
                Err(error) => {
                    tracing::info!(%error, rule = %rule.id, "automation rule reply was unusable");
                    continue;
                }
            };
            for change in changes {
                if let Some(ticket) = chunk.iter().find(|ticket| ticket.slug == change.slug) {
                    apply(state, &entry, rule, &ticket.id, &change);
                }
            }
        }
    }
}

struct SessionRule<'a> {
    reference: &'a str,
    settings: &'a Settings,
    rule: &'a AutomationRule,
    command_id: &'a str,
    mode: SessionMode,
}

/// Ask the launcher to start a session rule's AI session for one new ticket, or record on the
/// ticket why it cannot start.
fn session_rule(
    state: &AppState,
    entry: &crate::multistore::StoreEntry,
    engine: &Engine,
    session: SessionRule<'_>,
    ticket: &hotsheet_model::Ticket,
) {
    let rule = session.rule;
    let command = hotsheet_ticketing::commands::from_settings(session.settings)
        .ok()
        .and_then(|commands| {
            commands.into_iter().find(|command| {
                command.id == session.command_id
                    && command.kind == hotsheet_ticketing::commands::CommandKind::Ai
            })
        });
    let Some(command) = command else {
        add_note(
            state,
            entry,
            &ticket.id,
            format!(
                "Automation rule {} could not start a session",
                rule.name.trim()
            ),
            format!(
                "Automation rule **{}** could not start an AI session: the project has no AI command `{}`.",
                rule.name.trim(),
                session.command_id
            ),
        );
        return;
    };
    let qualified = format!(
        "{}:{}",
        crate::multistore::store_url_id(&entry.store),
        ticket.id
    );
    let prompt = session_prompt(
        command.prompt.as_deref().unwrap_or_default(),
        rule,
        &ticket.slug,
        &qualified,
    );
    (engine.launch)(SessionRequest {
        reference: session.reference.to_owned(),
        rule_id: rule.id.clone(),
        rule_name: rule.name.trim().to_owned(),
        command_id: command.id.clone(),
        command_title: command.title.trim().to_owned(),
        ticket_id: qualified,
        ticket_slug: ticket.slug.clone(),
        tool: rule.ai_tool.clone(),
        prompt,
        terminal: session.mode == SessionMode::Terminal,
    });
}

/// The turn a session rule sends: the command's own prompt, applied to the matched ticket.
pub(crate) fn session_prompt(
    command_prompt: &str,
    rule: &AutomationRule,
    slug: &str,
    qualified_id: &str,
) -> String {
    let command_prompt = command_prompt.trim();
    let target = format!(
        "Automation rule \"{}\" matched the new ticket {slug} (qualified id {qualified_id}). Apply \
this to that exact ticket: read its full details and notes before acting. The ticket is already \
claimed by this AI session.",
        rule.name.trim().replace('"', "'")
    );
    if command_prompt.is_empty() {
        format!("$hotsheet {target}")
    } else {
        format!("{command_prompt}\n\n{target}")
    }
}

/// Start the session through the AI command delivery path and record the outcome on the ticket.
async fn start_session(state: &AppState, request: SessionRequest) {
    let start = if request.terminal {
        let claim_note = format!("Automation rule {}", request.rule_name);
        crate::routes::ticket_terminals::start_ai_terminal_for_ticket(
            state,
            crate::routes::ticket_terminals::TicketTerminalStart {
                reference: &request.reference,
                command_id: &request.command_id,
                ticket_id: &request.ticket_id,
                ticket_slug: &request.ticket_slug,
                tool: request.tool.as_deref(),
                prompt: &request.prompt,
                claim_note: &claim_note,
            },
        )
        .await
    } else {
        crate::routes::command_schedules::start_ai_session_for_ticket(
            state,
            &request.reference,
            &request.command_id,
            &request.ticket_id,
            &request.ticket_slug,
            request.tool.as_deref(),
            &request.prompt,
        )
        .await
    };
    let place = if request.terminal {
        "in a new terminal"
    } else {
        "in the background"
    };
    let Some((store, native)) = request.ticket_id.split_once(':') else {
        return;
    };
    let (Some(entry), Ok(id)) = (state.host.get(store), native.parse::<Ulid>()) else {
        return;
    };
    let (summary, text) = match start {
        crate::routes::command_schedules::TicketSessionStart::Started { tool } => (
            format!(
                "Automation rule {} started an AI session",
                request.rule_name
            ),
            format!(
                "Automation rule **{}** started an AI session ({tool}) {place} with the command **{}** for this ticket.",
                request.rule_name, request.command_title
            ),
        ),
        crate::routes::command_schedules::TicketSessionStart::Failed { reason } => (
            format!(
                "Automation rule {} could not start a session",
                request.rule_name
            ),
            format!(
                "Automation rule **{}** could not start an AI session {place} with the command **{}** (`{reason}`).",
                request.rule_name, request.command_title
            ),
        ),
    };
    let entry = entry.clone();
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || add_note(&state, &entry, &id, summary, text)).await;
}

/// Add one note from the automation actor and announce the change.
fn add_note(
    state: &AppState,
    entry: &crate::multistore::StoreEntry,
    id: &Ulid,
    summary: String,
    text: String,
) {
    match ops::add_note_with_metadata(
        &entry.store,
        id,
        Ulid::new(),
        crate::now(),
        hotsheet_model::NoteKind::default(),
        ops::NoteMetadataInput {
            summary: Some(summary),
            actor: Some(system_actor()),
            ..ops::NoteMetadataInput::default()
        },
        text,
    ) {
        Ok(updated) => state.changed_in(entry, "updated", &updated),
        Err(error) => tracing::warn!(%error, "automation rule could not add its note"),
    }
}

fn system_actor() -> hotsheet_model::NoteActor {
    hotsheet_model::NoteActor {
        role: hotsheet_model::AttachmentActorRole::System,
        id: Some(AUTOMATION_ACTOR.into()),
    }
}

/// Write one ticket's triage changes and the note that explains them.
fn apply(
    state: &AppState,
    entry: &crate::multistore::StoreEntry,
    rule: &AutomationRule,
    id: &Ulid,
    change: &TriageChange,
) {
    let Ok(current) = entry.store.read_ticket(id) else {
        return;
    };
    if matches!(current.status, Status::Deleted | Status::Moved) {
        return;
    }
    let tags = (!change.add_tags.is_empty()).then(|| {
        let mut tags = current.tags.clone();
        for tag in &change.add_tags {
            if !tags.iter().any(|known| known.eq_ignore_ascii_case(tag)) {
                tags.push(tag.clone());
            }
        }
        tags
    });
    // A person may have moved the ticket on while the AI was thinking; never undo that.
    let status = change
        .status
        .filter(|_| matches!(current.status, Status::Backlog | Status::NotStarted));
    let patch = ops::TicketPatch {
        tags,
        priority: change.priority,
        up_next: change.up_next,
        status,
        category: change.category.clone(),
        actor: Some(system_actor()),
        ..ops::TicketPatch::default()
    };
    match ops::update(&entry.store, id, crate::now(), patch) {
        Ok(updated) => state.changed_in(entry, "updated", &updated),
        Err(error) => {
            tracing::warn!(%error, rule = %rule.id, "automation rule could not write a change");
            return;
        }
    }
    let applied = TriageChange {
        status,
        ..change.clone()
    };
    let note = ops::add_note_with_metadata(
        &entry.store,
        id,
        Ulid::new(),
        crate::now(),
        hotsheet_model::NoteKind::default(),
        ops::NoteMetadataInput {
            summary: Some(format!(
                "Automation rule {} triaged this ticket",
                rule.name.trim()
            )),
            actor: Some(system_actor()),
            ..ops::NoteMetadataInput::default()
        },
        triage_note(rule, &applied),
    );
    match note {
        Ok(updated) => state.changed_in(entry, "updated", &updated),
        Err(error) => {
            tracing::warn!(%error, rule = %rule.id, "automation rule could not add its note")
        }
    }
}

/// Try the rule's tool, or the project's configured tools in order, within one turn budget.
fn ask_tools(state: &AppState, request: &TriageRequest<'_>) -> Result<String, String> {
    let order = match &request.rule.ai_tool {
        Some(tool) => vec![tool.clone()],
        None => hotsheet_ticketing::sync_ai::configured_ai_tools(request.settings),
    };
    if order.is_empty() {
        return Err("no default AI tool is configured for this project".into());
    }
    let available = hotsheet_plugins::detected_drivable_plugins(&state.plugin_dirs)
        .iter()
        .map(|plugin| plugin.id().to_owned())
        .collect::<Vec<_>>();
    let deadline = Instant::now() + TURN_LIMIT;
    try_ordered_tools(&order, &available, |tool| {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("turn budget exhausted".into());
        }
        let reply = run_private_turn(
            state,
            &PrivateTurn {
                project_root: request.project_root,
                store_root: request.store_root,
                prompt: request.prompt,
                label: "hotsheet-automation",
            },
            tool,
            remaining,
        )?;
        // A completed but unusable reply leaves room for the next configured tool.
        parse_triage_reply(&reply, request.tickets, request.categories)
            .map_err(|error| format!("unusable automation reply: {error}"))?;
        Ok(reply)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Duration;

    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    use axum::extract::State;

    use hotsheet_model::Priority;
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata};

    struct Harness {
        _dir: tempfile::TempDir,
        state: AppState,
        entry: crate::multistore::StoreEntry,
        code: PathBuf,
        prompts: Arc<Mutex<Vec<String>>>,
        launches: Arc<Mutex<Vec<SessionRequest>>>,
    }

    /// A served Git store linked to a registered checkout, with the rules running on a scripted
    /// `ask` that answers `reply(prompt)` and records every prompt.
    fn harness(reply: impl Fn(&str) -> String + Send + Sync + 'static) -> Harness {
        harness_with(reply, |_, state| state)
    }

    /// [`harness`], with `configure` adjusting the server state before the rules start.
    fn harness_with(
        reply: impl Fn(&str) -> String + Send + Sync + 'static,
        configure: impl FnOnce(&Path, AppState) -> AppState,
    ) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let code = dir.path().join("code");
        std::fs::create_dir_all(&code).unwrap();
        let store =
            FsStore::init_git(dir.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
        let registry = dir.path().join("home/checkouts.json");
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry)
            .register(&code, None, None, vec![store.root().to_path_buf()])
            .unwrap();
        let state = configure(
            dir.path(),
            AppState::new(store, "secret".into())
                .unwrap()
                .with_machine_home(dir.path().join("home"))
                .with_checkout_registry(&registry),
        );
        state.host.register(state.default_entry());
        let entry = state.default_entry();
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let seen = prompts.clone();
        let launches = Arc::new(Mutex::new(Vec::new()));
        let launched = launches.clone();
        drop(spawn_automation_with(
            state.clone(),
            Arc::new(move |request: &TriageRequest<'_>| {
                seen.lock().unwrap().push(request.prompt.to_owned());
                Ok(reply(request.prompt))
            }),
            Arc::new(move |request: SessionRequest| launched.lock().unwrap().push(request)),
        ));
        Harness {
            _dir: dir,
            state,
            entry,
            code,
            prompts,
            launches,
        }
    }

    fn set_rules(harness: &Harness, rules: serde_json::Value) {
        Settings::for_project(&harness.code)
            .set(
                hotsheet_ticketing::automation::SETTING,
                rules,
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
    }

    fn create(harness: &Harness, title: &str, tags: &[&str]) -> hotsheet_model::Ticket {
        ops::create(
            &harness.entry.store,
            Ulid::new(),
            "HS",
            crate::now(),
            NewTicket {
                title: title.into(),
                tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
                ..NewTicket::default()
            },
        )
        .unwrap()
    }

    fn slugs(prompt: &str) -> Vec<String> {
        let context: serde_json::Value =
            serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
        context["tickets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|ticket| ticket["slug"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn wait_for(mut done: impl FnMut() -> bool) -> bool {
        for _ in 0..200 {
            if done() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// HS2-RTPZFT: matching new tickets are triaged in one coalesced turn per rule; the
    /// changes and a note naming the rule are written by the automation actor; a ticket the
    /// search does not match is never offered, and the rule's own writes do not ask again.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_rtpzft_matching_new_tickets_are_triaged_once_with_a_note() {
        let harness = harness(|prompt| {
            let changes: Vec<serde_json::Value> = slugs(prompt)
                .into_iter()
                .map(|slug| {
                    serde_json::json!({"slug": slug, "add_tags": ["triaged"], "priority": "high",
                                       "up_next": true, "category": "bug",
                                       "reason": "Synthetic reason."})
                })
                .collect();
            serde_json::json!({ "changes": changes }).to_string()
        });
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "off", "name": "Disabled", "enabled": false,
                 "action": {"kind": "triage", "instructions": "Never runs."}},
                {"id": "ux", "name": "UX intake", "when": "tag:ux-review",
                 "action": {"kind": "session", "command_id": "ux-intake"}},
                {"id": "triage-ux", "name": "Triage UX", "when": "tag:ux-review",
                 "action": {"kind": "triage", "instructions": "Tag and prioritize."}}
            ]),
        );
        let first = create(&harness, "First UX report", &["ux-review"]);
        let second = create(&harness, "Second UX report", &["ux-review"]);
        let other = create(&harness, "Unrelated", &[]);
        harness.state.changed_in(&harness.entry, "created", &first);
        harness.state.changed_in(&harness.entry, "changed", &second);
        harness.state.changed_in(&harness.entry, "created", &other);

        let store = harness.entry.store.clone();
        let (a, b) = (first.id, second.id);
        assert!(
            wait_for(|| {
                [a, b].iter().all(|id| {
                    store
                        .read_ticket(id)
                        .unwrap()
                        .notes
                        .iter()
                        .any(|note| note.text.contains("Automation rule **Triage UX**"))
                })
            })
            .await,
            "both matching tickets were triaged"
        );
        for id in [a, b] {
            let ticket = store.read_ticket(&id).unwrap();
            assert_eq!(ticket.tags, ["ux-review", "triaged"]);
            assert_eq!(ticket.priority, Priority::High);
            assert!(ticket.up_next);
            assert_eq!(ticket.category, "bug");
            let note = ticket
                .notes
                .iter()
                .find(|note| note.text.contains("Triage UX"))
                .unwrap();
            assert!(note.text.contains("Reason: Synthetic reason."));
            assert_eq!(
                note.actor.as_ref().and_then(|actor| actor.id.as_deref()),
                Some(AUTOMATION_ACTOR)
            );
        }
        let prompts = harness.prompts.lock().unwrap().clone();
        assert_eq!(prompts.len(), 1, "one coalesced turn: {prompts:?}");
        assert!(prompts[0].contains("Tag and prioritize."));
        assert!(!prompts[0].contains("Unrelated"));
        assert!(!prompts[0].contains("Never runs."));
        let untouched = store.read_ticket(&other.id).unwrap();
        assert!(untouched.tags.is_empty());
        assert!(!untouched.up_next);

        // Later edits, including the rule's own, never ask again.
        harness.state.changed_in(&harness.entry, "updated", &first);
        harness.state.changed_in(&harness.entry, "changed", &second);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert_eq!(harness.prompts.lock().unwrap().len(), 1);
    }

    /// HS2-RTPZFT: rules run in order and a later rule's search sees an earlier rule's tags.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_rtpzft_later_rules_see_earlier_changes() {
        let harness = harness(|prompt| {
            let tag = if prompt.contains("First rule") {
                "needs-review"
            } else {
                "reviewed"
            };
            let changes: Vec<serde_json::Value> = slugs(prompt)
                .into_iter()
                .map(|slug| serde_json::json!({"slug": slug, "add_tags": [tag]}))
                .collect();
            serde_json::json!({ "changes": changes }).to_string()
        });
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "first", "name": "First rule",
                 "action": {"kind": "triage", "instructions": "First rule."}},
                {"id": "second", "name": "Second rule", "when": "tag:needs-review",
                 "action": {"kind": "triage", "instructions": "Second rule."}}
            ]),
        );
        let ticket = create(&harness, "Chained", &[]);
        harness.state.changed_in(&harness.entry, "created", &ticket);
        let store = harness.entry.store.clone();
        assert!(
            wait_for(|| store.read_ticket(&ticket.id).unwrap().tags.len() == 2).await,
            "both rules ran"
        );
        assert_eq!(
            store.read_ticket(&ticket.id).unwrap().tags,
            ["needs-review", "reviewed"]
        );
        assert_eq!(harness.prompts.lock().unwrap().len(), 2);
    }

    /// HS2-RTPZFT: no rules, or only session rules, spend no turn; an unusable reply writes
    /// nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_rtpzft_no_triage_rule_or_unusable_reply_writes_nothing() {
        let harness = harness(|_| "I would rather not.".into());
        let none = create(&harness, "No rules", &[]);
        harness.state.changed_in(&harness.entry, "created", &none);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert!(harness.prompts.lock().unwrap().is_empty());

        set_rules(
            &harness,
            serde_json::json!([
                {"id": "triage", "name": "Triage",
                 "action": {"kind": "triage", "instructions": "Sort it."}}
            ]),
        );
        let ticket = create(&harness, "Unusable reply", &[]);
        harness.state.changed_in(&harness.entry, "created", &ticket);
        assert!(wait_for(|| !harness.prompts.lock().unwrap().is_empty()).await);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after = harness.entry.store.read_ticket(&ticket.id).unwrap();
        assert!(after.tags.is_empty());
        assert!(after.notes.is_empty());
    }

    fn set_commands(harness: &Harness) {
        Settings::for_project(&harness.code)
            .set(
                "commands",
                serde_json::json!([
                    {"id": "ux-intake", "title": "Process UX review intake", "kind": "ai",
                     "prompt": "Split this UX review intake ticket into tickets."},
                    {"id": "build", "title": "Build", "program": "true", "args": []}
                ]),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
    }

    fn notes_with(harness: &Harness, id: &Ulid, needle: &str) -> usize {
        harness
            .entry
            .store
            .read_ticket(id)
            .unwrap()
            .notes
            .iter()
            .filter(|note| note.text.contains(needle))
            .count()
    }

    /// HS2-DFC0T3: a background session rule asks the launcher once per matching new ticket,
    /// with the command's prompt applied to that ticket and the rule's tool; only the first
    /// matching session rule launches, and an unmatched ticket never does.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_dfc0t3_session_rule_launches_the_command_for_each_match() {
        let harness = harness(|_| r#"{"changes":[]}"#.into());
        set_commands(&harness);
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "ux", "name": "UX intake", "when": "tag:ux-review", "ai_tool": "codex",
                 "action": {"kind": "session", "command_id": "ux-intake"}},
                {"id": "again", "name": "Second session rule",
                 "action": {"kind": "session", "command_id": "ux-intake"}}
            ]),
        );
        let first = create(&harness, "First UX report", &["ux-review"]);
        let other = create(&harness, "Unrelated", &[]);
        harness.state.changed_in(&harness.entry, "created", &first);
        harness.state.changed_in(&harness.entry, "created", &other);
        assert!(wait_for(|| harness.launches.lock().unwrap().len() == 2).await);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let launches = harness.launches.lock().unwrap().clone();
        assert_eq!(launches.len(), 2, "one launch per ticket: {launches:?}");
        let ux = launches
            .iter()
            .find(|launch| launch.ticket_slug == first.slug)
            .unwrap();
        assert_eq!(ux.rule_id, "ux");
        assert_eq!(ux.command_id, "ux-intake");
        assert_eq!(ux.command_title, "Process UX review intake");
        assert_eq!(ux.tool.as_deref(), Some("codex"));
        assert_eq!(
            ux.ticket_id,
            format!(
                "{}:{}",
                crate::multistore::store_url_id(&harness.entry.store),
                first.id
            )
        );
        assert!(
            ux.prompt
                .starts_with("Split this UX review intake ticket into tickets.")
        );
        assert!(ux.prompt.contains(&first.slug));
        let rest = launches
            .iter()
            .find(|launch| launch.ticket_slug == other.slug)
            .unwrap();
        assert_eq!(
            rest.rule_id, "again",
            "the unmatched ticket falls to the next rule"
        );
        assert!(harness.prompts.lock().unwrap().is_empty(), "no triage turn");
    }

    /// HS2-DFC0T3: a rule naming a missing or shell command never launches; each leaves one
    /// explaining note. HS2-NEHY0F: a terminal rule launches, asking for a new terminal.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_dfc0t3_unstartable_session_rules_note_why() {
        let harness = harness(|_| r#"{"changes":[]}"#.into());
        set_commands(&harness);
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "term", "name": "Terminal rule", "when": "tag:term",
                 "action": {"kind": "session", "command_id": "ux-intake", "mode": "terminal"}},
                {"id": "shell", "name": "Shell rule", "when": "tag:shell",
                 "action": {"kind": "session", "command_id": "build"}},
                {"id": "gone", "name": "Missing rule", "when": "tag:gone",
                 "action": {"kind": "session", "command_id": "nope"}}
            ]),
        );
        let term = create(&harness, "Terminal", &["term"]);
        let shell = create(&harness, "Shell", &["shell"]);
        let gone = create(&harness, "Gone", &["gone"]);
        for ticket in [&term, &shell, &gone] {
            harness.state.changed_in(&harness.entry, "created", ticket);
        }
        assert!(
            wait_for(|| {
                harness.launches.lock().unwrap().len() == 1
                    && notes_with(&harness, &shell.id, "Shell rule") == 1
                    && notes_with(&harness, &gone.id, "Missing rule") == 1
            })
            .await
        );
        assert!(notes_with(&harness, &shell.id, "no AI command `build`") == 1);
        let launches = harness.launches.lock().unwrap().clone();
        assert_eq!(launches[0].ticket_slug, term.slug);
        assert!(
            launches[0].terminal,
            "a terminal rule asks for a new terminal"
        );
        assert_eq!(notes_with(&harness, &term.id, "Terminal rule"), 0);
    }

    /// HS2-DFC0T3: the real launch path goes through the AI command delivery; when the rule's AI
    /// tool is not installed it starts nothing, leaves the ticket unclaimed, and notes why on the ticket.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_dfc0t3_real_launch_without_a_tool_notes_the_failure() {
        let harness = harness(|_| r#"{"changes":[]}"#.into());
        set_commands(&harness);
        let ticket = create(&harness, "Intake without a tool", &["ux-review"]);
        let reference = harness.state.checkout_registry.list().unwrap()[0]
            .id
            .clone();
        start_session(
            &harness.state,
            SessionRequest {
                reference,
                rule_id: "ux".into(),
                rule_name: "UX intake".into(),
                command_id: "ux-intake".into(),
                command_title: "Process UX review intake".into(),
                ticket_id: format!(
                    "{}:{}",
                    crate::multistore::store_url_id(&harness.entry.store),
                    ticket.id
                ),
                ticket_slug: ticket.slug.clone(),
                // A tool no machine has, so the test never drives a real installed AI tool.
                tool: Some("hs2-dfc0t3-missing-tool".into()),
                prompt: "Split it.".into(),
                terminal: false,
            },
        )
        .await;
        assert_eq!(
            notes_with(&harness, &ticket.id, "could not start an AI session"),
            1
        );
        assert_eq!(
            notes_with(&harness, &ticket.id, "`ai_provider_unavailable`"),
            1
        );
        let after = harness.entry.store.read_ticket(&ticket.id).unwrap();
        assert!(after.claimed_by.is_none());
        assert_eq!(after.status, Status::NotStarted);
    }

    // A `#!/bin/sh` stand-in for an installed AI tool: Unix only (HS2-6EW369).
    #[cfg(unix)]
    /// HS2-NEHY0F: a synthetic AI tool plugin under the test's own plugin directory. Its launch
    /// program records its arguments under `<dir>/args/<terminal id>` and stays running. With
    /// `prompt_args` it takes its first prompt on the command line; without, it is messaged
    /// through a reported push mechanism once it is ready.
    fn fake_terminal_tool(dir: &Path, tool: &str, prompt_args: bool) -> PathBuf {
        let bin = dir.join("bin");
        let out = dir.join("args");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let program = bin.join(tool);
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\n{{ for arg in \"$@\"; do printf '%s\\n' \"$arg\"; done; echo --end--; }} > '{}/'\"$HOTSHEET_TERMINAL_ID\"\nexec sleep 60\n",
                out.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let plugins = dir.join("plugins");
        let plugin = plugins.join(tool);
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(plugin.join("instructions.md"), "Synthetic agent\n").unwrap();
        let launch = if prompt_args {
            r#"prompt_args = ["--prompt", "{prompt}"]"#.to_owned()
        } else {
            "[session_push]\nmechanism = \"claude-inbox\"".to_owned()
        };
        std::fs::write(
            plugin.join("manifest.toml"),
            format!(
                r#"
id = "{tool}"
display_name = "{tool}"
product_name = "Synthetic agent"
tier = "cli-agent"
[detection]
binaries = ["{tool}"]
[drive]
transport = "acp"
program = "{tool}"
args = []
content = "arg"
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[launch]
program = {program:?}
args = ["--synthetic"]
{launch}
"#,
                program = program.display().to_string(),
            ),
        )
        .unwrap();
        plugins
    }

    // A `#!/bin/sh` stand-in for an installed AI tool: Unix only (HS2-6EW369).
    #[cfg(unix)]
    fn terminal_harness(tool: &'static str, prompt_args: bool) -> Harness {
        harness_with(
            |_| r#"{"changes":[]}"#.into(),
            move |dir, state| {
                let plugins = fake_terminal_tool(dir, tool, prompt_args);
                state
                    .with_plugin_dirs(vec![plugins])
                    .with_ai_tool_discovery(Duration::from_secs(3600), move |_, _, _| {
                        vec![hotsheet_plugins::AiToolDescriptor {
                            id: tool.into(),
                            display_name: tool.into(),
                            ..Default::default()
                        }]
                    })
            },
        )
    }

    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    fn terminal_request(harness: &Harness, ticket: &hotsheet_model::Ticket) -> SessionRequest {
        SessionRequest {
            reference: harness.state.checkout_registry.list().unwrap()[0]
                .id
                .clone(),
            rule_id: "ux".into(),
            rule_name: "UX intake".into(),
            command_id: "ux-intake".into(),
            command_title: "Process UX review intake".into(),
            ticket_id: format!(
                "{}:{}",
                crate::multistore::store_url_id(&harness.entry.store),
                ticket.id
            ),
            ticket_slug: ticket.slug.clone(),
            tool: None,
            prompt: "Split it into tickets.".into(),
            terminal: true,
        }
    }

    /// The arguments the fake tool recorded for terminal `id` (bounded wait: the PTY child
    /// starts asynchronously).
    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    async fn recorded(harness: &Harness, id: &str) -> Vec<String> {
        let path = harness._dir.path().join("args").join(id);
        let mut text = String::new();
        assert!(
            wait_for(|| {
                text = std::fs::read_to_string(&path).unwrap_or_default();
                text.ends_with("--end--\n")
            })
            .await,
            "the tool never started in terminal {id}"
        );
        text.lines()
            .take_while(|line| *line != "--end--")
            .map(str::to_owned)
            .collect()
    }

    /// The terminal's tab name as every client reads it, from `GET /terminals`.
    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    async fn terminal_named(harness: &Harness, id: &str) -> Option<String> {
        let axum::Json(list) = crate::list_terminals(State(harness.state.clone())).await;
        list.into_iter()
            .find(|info| info.id == id)
            .and_then(|info| {
                serde_json::to_value(info).unwrap()["name"]
                    .as_str()
                    .map(str::to_owned)
            })
    }

    /// HS2-NEHY0F: a terminal rule opens a new AI terminal in the checkout for a tool that takes
    /// its first prompt at launch: the ticket is claimed by that terminal's session, the prompt
    /// is on the tool's command line, the tab is named for the command and the ticket, the note
    /// says so, and closing the terminal releases the claim.
    // A `#!/bin/sh` stand-in for an installed AI tool: Unix only (HS2-6EW369).
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_nehy0f_a_terminal_rule_opens_a_named_ai_terminal_with_the_prompt() {
        let harness = terminal_harness("hs2-nehy0f-launch", true);
        set_commands(&harness);
        let ticket = create(&harness, "Intake in a terminal", &["ux-review"]);
        let mut events = harness.state.subscribe();
        start_session(&harness.state, terminal_request(&harness, &ticket)).await;
        let after = harness.entry.store.read_ticket(&ticket.id).unwrap();
        let worker = after
            .claimed_by
            .clone()
            .expect("the terminal session claims the ticket");
        let id = worker
            .strip_prefix("hs2-nehy0f-launch-")
            .expect("claimed by <tool>-<terminal id>")
            .to_owned();
        assert_eq!(after.status, Status::Started);
        assert_eq!(
            recorded(&harness, &id).await,
            ["--synthetic", "--prompt", "Split it into tickets."]
        );
        assert_eq!(
            terminal_named(&harness, &id).await.as_deref(),
            Some(format!("Process UX review intake · {}", ticket.slug).as_str())
        );
        assert_eq!(
            notes_with(
                &harness,
                &ticket.id,
                "started an AI session (hs2-nehy0f-launch) in a new terminal"
            ),
            1
        );
        let mut announced = false;
        while let Ok(event) = events.try_recv() {
            announced |= event.kind == "terminal_ai_connection" && event.id == id;
        }
        assert!(announced, "open drawers are told to list the terminal");
        crate::kill_terminal(State(harness.state.clone()), axum::extract::Path(id))
            .await
            .unwrap();
        let store = harness.entry.store.clone();
        assert!(
            wait_for(|| store.read_ticket(&ticket.id).unwrap().claimed_by.is_none()).await,
            "closing the terminal releases its claim"
        );
    }

    /// A push adapter standing in for a tool's session, recording each prompt.
    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    struct RecordingPush(Arc<Mutex<Vec<String>>>);

    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    impl hotsheet_aitools::session_push::SessionPush for RecordingPush {
        fn mechanism(&self) -> &'static str {
            "synthetic"
        }
        fn session_id(&self) -> Option<String> {
            None
        }
        fn message(
            &self,
            message: &hotsheet_aitools::session_push::PushMessage,
        ) -> Result<
            hotsheet_aitools::session_push::PushReceipt,
            hotsheet_aitools::session_push::PushError,
        > {
            if let hotsheet_aitools::session_push::PushMessage::Prompt { text, .. } = message {
                self.0.lock().unwrap().push(text.clone());
            }
            Ok(hotsheet_aitools::session_push::PushReceipt {
                mechanism: "synthetic",
                session_id: None,
                confirmed: true,
            })
        }
    }

    /// HS2-NEHY0F: a tool that is messaged rather than prompted at launch gets nothing on its
    /// command line; its prompt waits until the tool can take messages and is pushed once, on
    /// the readiness event that retries orchestrator role prompts.
    // A `#!/bin/sh` stand-in for an installed AI tool: Unix only (HS2-6EW369).
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_nehy0f_a_messaged_tool_gets_its_prompt_once_when_ready() {
        let harness = terminal_harness("hs2-nehy0f-push", false);
        set_commands(&harness);
        let ticket = create(&harness, "Intake for a messaged tool", &["ux-review"]);
        start_session(&harness.state, terminal_request(&harness, &ticket)).await;
        let worker = harness
            .entry
            .store
            .read_ticket(&ticket.id)
            .unwrap()
            .claimed_by
            .expect("claimed");
        let id = worker.strip_prefix("hs2-nehy0f-push-").unwrap().to_owned();
        assert_eq!(recorded(&harness, &id).await, ["--synthetic"]);
        // The tool reports in: its adapter registers, and the readiness event pushes the prompt.
        let prompts = Arc::new(Mutex::new(Vec::new()));
        crate::routes::session_messages::register(
            &harness.state,
            &id,
            Arc::new(RecordingPush(prompts.clone())),
        );
        crate::routes::orchestration_sessions::note_session_change(&harness.state, &id);
        assert!(wait_for(|| !prompts.lock().unwrap().is_empty()).await);
        // A later readiness event (a finished turn) does not push it again.
        crate::routes::orchestration_sessions::note_session_change(&harness.state, &id);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(*prompts.lock().unwrap(), ["Split it into tickets."]);
        crate::kill_terminal(State(harness.state.clone()), axum::extract::Path(id))
            .await
            .unwrap();
    }

    /// HS2-NEHY0F: a ticket another worker holds opens no terminal and notes why.
    // A `#!/bin/sh` stand-in for an installed AI tool: Unix only (HS2-6EW369).
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_nehy0f_a_claimed_ticket_opens_no_terminal() {
        let harness = terminal_harness("hs2-nehy0f-claimed", true);
        set_commands(&harness);
        let ticket = create(&harness, "Already worked", &["ux-review"]);
        let now = crate::now();
        ops::claim_with_eta(
            &harness.entry.store,
            &ticket.id,
            &now,
            now.plus_minutes(30),
            "someone-else",
            None,
            None,
        )
        .unwrap();
        start_session(&harness.state, terminal_request(&harness, &ticket)).await;
        assert_eq!(
            notes_with(
                &harness,
                &ticket.id,
                "could not start an AI session in a new terminal"
            ),
            1
        );
        assert_eq!(notes_with(&harness, &ticket.id, "`ticket_claimed`"), 1);
        assert_eq!(
            harness
                .entry
                .store
                .read_ticket(&ticket.id)
                .unwrap()
                .claimed_by
                .as_deref(),
            Some("someone-else")
        );
        assert!(
            crate::routes::terminals::try_live_terminal_infos(&harness.state)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn hs2_dfc0t3_session_prompt_applies_the_command_to_the_ticket() {
        let rule: AutomationRule = serde_json::from_value(serde_json::json!(
            {"id": "ux", "name": "UX \"intake\"",
             "action": {"kind": "session", "command_id": "ux-intake"}}
        ))
        .unwrap();
        let prompt = session_prompt("  Do the thing.  ", &rule, "HS-1", "c:01X");
        assert!(prompt.starts_with("Do the thing.\n\nAutomation rule \"UX 'intake'\" matched"));
        assert!(prompt.contains("HS-1 (qualified id c:01X)"));
        assert!(
            session_prompt("", &rule, "HS-1", "c:01X").starts_with("$hotsheet Automation rule")
        );
    }

    #[test]
    fn hs2_rtpzft_new_means_recent_and_live_in_any_group() {
        let now = time::OffsetDateTime::now_utc();
        let ticket =
            |minutes_old: i64, group: Option<&str>, status: Status| hotsheet_model::Ticket {
                created_at: hotsheet_model::Timestamp::from_datetime(
                    now - time::Duration::minutes(minutes_old),
                ),
                group: group.map(str::to_owned),
                status,
                ..hotsheet_model::Ticket::default()
            };
        assert!(is_new(&ticket(0, None, Status::NotStarted), now));
        assert!(is_new(&ticket(0, Some("g1"), Status::Backlog), now));
        assert!(!is_new(&ticket(11, None, Status::NotStarted), now));
        assert!(!is_new(&ticket(0, None, Status::Deleted), now));
        assert!(!is_new(&ticket(0, None, Status::Moved), now));
    }
}
