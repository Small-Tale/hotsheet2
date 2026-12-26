//! Automation rules for new tickets (HS2-RTPZFT, `docs/39-automation-rules.md`).
//!
//! Every new ticket in one of a project's Git stores is offered to the project's enabled
//! automation rules, in order, however it was created. "New" follows automatic grouping
//! (`docs/35` §35.8): a server write's `created` event, or an external write the watcher reports
//! for a ticket created within [`auto_group::NEW_TICKET_WINDOW`]. New tickets are coalesced per
//! store for [`auto_group::COALESCE`], and each ticket is considered at most once per server run,
//! so the sessions' own writes never trigger the rules again.
//!
//! Every rule starts an AI session for each matching new ticket through the same provider order,
//! claim fence and failure notes as a manual AI command run. A rule's session holds no work
//! claim while it runs, in the background (HS2-0AK8SE) or in a terminal (HS2-8Y3M16): the launch
//! claim only fences the start, so a worker's `claim` is never refused behind a rule that only
//! sets a milestone or other fields. An
//! `instructions` rule's session receives the rule's own instructions and can do any work they
//! ask for; Hot Sheet does not limit it to a field list (HS2-V34WMB). A `session` rule's session
//! receives its saved AI command's prompt (HS2-DFC0T3). Either kind opens the session in a new,
//! visible AI terminal instead of the background when its mode is `terminal` (HS2-NEHY0F,
//! [`crate::routes::ticket_terminals`]).
//!
//! Every matching rule runs on a ticket, in list order, one at a time (HS2-EW11CA): a ticket's
//! chain starts the next rule's session only once the previous session is done, when a
//! background session's turn ends (HS2-0AK8SE) or a terminal session's terminal exits
//! (HS2-8Y3M16).
//! Each later rule's search is evaluated again against the ticket as it is then; a ticket that
//! has ended ends the chain, and an outside claim makes the chain wait for its release, up to
//! [`OUTSIDE_CLAIM_WAIT`]. The chain advances on the ticket's change events, a session's end and
//! a claim lease's expiry, never on a polling timer. Chains live in memory only, so a
//! server restart drops the rules still waiting. The built-in grouping rule stays in
//! [`crate::auto_group`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use hotsheet_model::{Status, Ulid};
use hotsheet_ticketing::automation::{AutomationRule, RuleAction, SessionMode, rule_matches};
use hotsheet_ticketing::commands::{CommandDefinition, CommandKind};
use hotsheet_ticketing::groups::GroupRegistry;
use hotsheet_ticketing::{Settings, ops};
use tokio::sync::broadcast::error::RecvError;

use crate::AppState;
use crate::auto_group::{COALESCE, NEW_TICKET_WINDOW};
use crate::automation_offered::OfferedRecord;
use crate::routes::command_schedules::CommandSource;

/// The system actor recorded on automation rule notes.
pub const AUTOMATION_ACTOR: &str = "hotsheet-automation";

/// What a rule's AI session runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionCommand {
    /// A saved AI command of the project (HS2-DFC0T3).
    Saved { id: String, title: String },
    /// The rule's own instructions, as an AI command named for the rule (HS2-V34WMB).
    Instructions,
}

/// One rule's request to start an AI session for a new ticket (HS2-DFC0T3, HS2-V34WMB).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequest {
    /// The checkout the ticket belongs to.
    pub reference: String,
    pub rule_id: String,
    pub rule_name: String,
    pub command: SessionCommand,
    /// The qualified ticket id, `<connection>:<native>`.
    pub ticket_id: String,
    pub ticket_slug: String,
    pub tool: Option<String>,
    pub prompt: String,
    /// Open the session in a new, visible AI terminal rather than the background
    /// (HS2-NEHY0F).
    pub terminal: bool,
    /// The rule's place among the rules that matched the ticket, `(n, of)`, when more than one
    /// matched (HS2-EW11CA).
    pub position: Option<(usize, usize)>,
}

impl SessionRequest {
    /// The AI command the delivery path resolves for this session.
    fn source(&self) -> CommandSource<'_> {
        match &self.command {
            SessionCommand::Saved { id, .. } => CommandSource::Saved(id),
            SessionCommand::Instructions => {
                CommandSource::Inline(Box::new(rule_command(&self.rule_id, &self.rule_name)))
            }
        }
    }

    /// How a ticket note names the rule: bold, with its place in the chain (HS2-EW11CA).
    fn rule_label(&self) -> String {
        rule_label(&self.rule_name, self.position)
    }

    /// How a ticket note names what the session runs.
    fn runs(&self) -> String {
        match &self.command {
            SessionCommand::Saved { title, .. } => format!("with the command **{title}**"),
            SessionCommand::Instructions => "with the rule's instructions".to_owned(),
        }
    }
}

/// The AI command an `instructions` rule's session runs: named for the rule, with the project's
/// ordered AI tools (or the rule's own tool). The prompt travels with the session request.
pub(crate) fn rule_command(rule_id: &str, rule_name: &str) -> CommandDefinition {
    serde_json::from_value(serde_json::json!({
        "id": format!("automation-rule-{rule_id}"),
        "title": rule_name,
        "kind": "ai",
    }))
    .expect("an AI command definition parses")
}

/// How long a chain waits for a claim someone else took between its rules before the remaining
/// rules give up (HS2-EW11CA).
pub const OUTSIDE_CLAIM_WAIT: Duration = Duration::from_secs(60 * 60);

/// Starts one AI session; injectable for tests. It must not block: the default spawns the
/// delivery on the server's runtime, records its outcome on the ticket, and then reports through
/// [`Finished`] whether the session holds the ticket's claim. The default launcher's sessions
/// hold none: a background session reports once its turn has ended (HS2-0AK8SE), a terminal
/// session once its terminal has exited (HS2-8Y3M16).
pub type Launch = Arc<dyn Fn(SessionRequest, Finished) + Send + Sync>;

/// What the rules worker receives.
enum Message {
    /// A change-bus event for one ticket.
    Event {
        store: String,
        id: String,
        kind: String,
    },
    /// A rule's session start resolved for a ticket's chain (HS2-EW11CA).
    Finished {
        store: String,
        id: Ulid,
        holding: bool,
    },
}

/// Reports a rule session's start outcome to the ticket's chain (HS2-EW11CA). Dropped without a
/// report, it reports that nothing started, so the chain never waits on a lost launch.
pub struct Finished {
    sender: Option<mpsc::Sender<Message>>,
    store: String,
    id: Ulid,
}

impl Finished {
    /// Report whether the rule's session now holds the ticket's claim; the chain then waits for
    /// that claim's release. A session that ended (a background turn, HS2-0AK8SE, or a terminal
    /// that exited, HS2-8Y3M16), or one that never started, holds none.
    pub fn report(mut self, holding: bool) {
        self.send(holding);
    }

    fn send(&mut self, holding: bool) {
        if let Some(sender) = self.sender.take() {
            let report = Message::Finished {
                store: self.store.clone(),
                id: self.id,
                holding,
            };
            let _ = sender.send(report); // reason: a closed channel means the rules worker stopped
        }
    }
}

impl Drop for Finished {
    fn drop(&mut self) {
        self.send(false);
    }
}

struct Engine {
    launch: Launch,
    /// The bus forwarder's sender, which [`Finished`] clones; weak, so the worker ends with the
    /// forwarder.
    sender: Weak<mpsc::Sender<Message>>,
    outside_wait: Duration,
}

/// Start the subscriber with the project's AI tools. The handle keeps the bus task.
pub fn spawn_automation(state: AppState) -> tokio::task::JoinHandle<()> {
    let launching = state.clone();
    let runtime = tokio::runtime::Handle::current();
    spawn_automation_with(
        state,
        Arc::new(move |request: SessionRequest, finished: Finished| {
            let state = launching.clone();
            runtime.spawn(async move {
                let holding = start_session(&state, request).await;
                finished.report(holding);
            });
        }),
    )
}

/// Start the subscriber with a given `launch` (tests pass a recording one).
pub fn spawn_automation_with(state: AppState, launch: Launch) -> tokio::task::JoinHandle<()> {
    spawn_engine(state, launch, OUTSIDE_CLAIM_WAIT)
}

fn spawn_engine(
    state: AppState,
    launch: Launch,
    outside_wait: Duration,
) -> tokio::task::JoinHandle<()> {
    let mut events = state.subscribe();
    let (queued, pending) = mpsc::channel::<Message>();
    let queued = Arc::new(queued);
    let worker = state.clone();
    let engine = Engine {
        launch,
        sender: Arc::downgrade(&queued),
        outside_wait,
    };
    std::thread::Builder::new()
        .name("hotsheet-automation".into())
        .spawn(move || work(&worker, &pending, &engine))
        .expect("spawn the automation rules worker");
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    // Every ticket event reaches the worker: `created` and `changed` offer a new
                    // ticket to the rules, and any event may advance that ticket's chain.
                    if !event.id.is_empty()
                        && queued
                            .send(Message::Event {
                                store: event.store,
                                id: event.id,
                                kind: event.kind,
                            })
                            .is_err()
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

/// One ticket's remaining rules (HS2-EW11CA).
struct Chain {
    /// The enabled rules that matched the new ticket, in list order.
    rules: Vec<AutomationRule>,
    /// The next rule to consider.
    next: usize,
    phase: Phase,
    /// When to look at the ticket again without an event: a claim lease's expiry or the end of
    /// the outside-claim wait.
    wake: Option<Instant>,
}

enum Phase {
    /// A rule's session is starting; wait for its [`Finished`] report.
    Starting,
    /// The rule's session holds the ticket's claim as `holder`.
    Running { holder: String },
    /// Someone else holds the claim; give up at `until`.
    Waiting { until: Instant },
}

type ChainKey = (String, Ulid);

/// Gather new tickets per store and run the rules on each store's batch once it has been quiet
/// for [`COALESCE`]; advance each ticket's chain on its events, its session's report, or its
/// wake time. Blocks on the channel while nothing is pending, so an idle server does no work.
fn work(state: &AppState, pending: &mpsc::Receiver<Message>, engine: &Engine) {
    let mut considered: HashSet<(String, Ulid)> = HashSet::new();
    // HS2-QX5JWW: each store's offers, read once per run from its machine-local record, so a
    // ticket offered before a restart is not offered again when a later write reports it.
    let mut offered: HashMap<String, OfferedRecord> = HashMap::new();
    let mut batches: BTreeMap<String, (Instant, Vec<Ulid>)> = BTreeMap::new();
    let mut chains: HashMap<ChainKey, Chain> = HashMap::new();
    loop {
        let next = batches
            .values()
            .map(|(due, _)| *due)
            .chain(chains.values().filter_map(|chain| chain.wake))
            .min();
        let received = match next {
            None => pending.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(due) => pending.recv_timeout(due.saturating_duration_since(Instant::now())),
        };
        match received {
            Ok(Message::Event { store, id, kind }) => {
                let Ok(id) = id.parse::<Ulid>() else { continue };
                let key = (store, id);
                if chains.contains_key(&key) {
                    step(state, engine, &mut chains, key.clone(), None);
                }
                if (kind == "created" || kind == "changed")
                    && considered.insert(key.clone())
                    && first_offer(state, &mut offered, &key)
                {
                    let batch = batches
                        .entry(key.0)
                        .or_insert_with(|| (Instant::now(), Vec::new()));
                    batch.0 = Instant::now() + COALESCE;
                    batch.1.push(id);
                }
            }
            Ok(Message::Finished { store, id, holding }) => {
                step(state, engine, &mut chains, (store, id), Some(holding));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        let woken: Vec<ChainKey> = chains
            .iter()
            .filter(|(_, chain)| chain.wake.is_some_and(|at| at <= now))
            .map(|(key, _)| key.clone())
            .collect();
        for key in woken {
            step(state, engine, &mut chains, key, None);
        }
        let due: Vec<String> = batches
            .iter()
            .filter(|(_, (at, _))| *at <= now)
            .map(|(store, _)| store.clone())
            .collect();
        for store in due {
            if let Some((_, ids)) = batches.remove(&store) {
                run_rules(state, &store, &ids, engine, &mut chains);
            }
        }
    }
}

/// HS2-QX5JWW: record `key`'s ticket as offered to its store's rules, unless an earlier server
/// run already offered it. A store this server does not host is left to `run_rules`, which
/// skips it anyway.
fn first_offer(
    state: &AppState,
    offered: &mut HashMap<String, OfferedRecord>,
    key: &(String, Ulid),
) -> bool {
    let Some(entry) = state.host.get(&key.0) else {
        return true;
    };
    let now_ms = (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
    let record = offered
        .entry(key.0.clone())
        .or_insert_with(|| OfferedRecord::load(&entry.store, now_ms));
    let ticket = key.1.to_string();
    record.expire(now_ms);
    if record.contains(&ticket) {
        return false;
    }
    record.offer(&entry.store, &ticket, now_ms);
    true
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

/// Offer one store's batch of new tickets to the enabled rules: each ticket that any rule matches
/// gets a chain of its matching rules, in list order, and its first rule starts (HS2-EW11CA).
fn run_rules(
    state: &AppState,
    store_id: &str,
    ids: &[Ulid],
    engine: &Engine,
    chains: &mut HashMap<ChainKey, Chain>,
) {
    let Some(entry) = state.host.get(store_id) else {
        return;
    };
    let store_root = entry.store.root().to_path_buf();
    let Some((_, project_root, settings)) = checkout_for(state, &store_root) else {
        return;
    };
    // HS2-FK6PBA: the enabled built-in rules first, then the project's own.
    let rules = match settings.effective_automation_rules() {
        Ok(rules) => rules,
        Err(error) => {
            tracing::warn!(%error, "automation rules are invalid; skipping");
            return;
        }
    };
    if !rules.iter().any(|rule| rule.enabled) {
        return;
    }
    let group_names = GroupRegistry::for_checkout(&project_root).names().ok();
    let now = time::OffsetDateTime::now_utc();
    for ticket in ids
        .iter()
        .filter_map(|id| entry.store.read_ticket(id).ok())
        .filter(|ticket| is_new(ticket, now))
    {
        let matching: Vec<AutomationRule> = rules
            .iter()
            .filter(|rule| rule.enabled && rule_matches(rule, &ticket, now, group_names.as_ref()))
            .cloned()
            .collect();
        if matching.is_empty() {
            continue;
        }
        let key = (store_id.to_owned(), ticket.id);
        let mut chain = Chain {
            rules: matching,
            next: 0,
            phase: Phase::Starting,
            wake: None,
        };
        if start_next(state, &entry, engine, &key, &mut chain, &ticket) {
            chains.insert(key, chain);
        }
    }
}

/// Advance one ticket's chain after an event, its session's report (`finished`, whether the
/// session holds the claim), or its wake time (HS2-EW11CA).
fn step(
    state: &AppState,
    engine: &Engine,
    chains: &mut HashMap<ChainKey, Chain>,
    key: ChainKey,
    finished: Option<bool>,
) {
    let Some(mut chain) = chains.remove(&key) else {
        return;
    };
    if advance(state, engine, &key, &mut chain, finished) {
        chains.insert(key, chain);
    }
}

/// Whether the chain goes on. The current rule's turn ends when its session reports that it holds
/// no claim (it did not start, or its background turn ended, HS2-0AK8SE), or when the session's
/// claim is gone; then a claim someone else holds makes the chain wait, and a free ticket gets the
/// next rule that still matches.
fn advance(
    state: &AppState,
    engine: &Engine,
    key: &ChainKey,
    chain: &mut Chain,
    finished: Option<bool>,
) -> bool {
    let Some(entry) = state.host.get(&key.0) else {
        return false;
    };
    let Ok(ticket) = entry.store.read_ticket(&key.1) else {
        return false;
    };
    if has_ended(&ticket) {
        return false;
    }
    let holder = live_holder(&ticket);
    match (&chain.phase, finished) {
        // Events while a session starts wait for its report.
        (Phase::Starting, None) => return true,
        (Phase::Starting, Some(true)) => {
            if let Some(holder) = holder.clone() {
                chain.phase = Phase::Running { holder };
                chain.wake = lease_wake(&ticket);
                return true;
            }
        }
        (Phase::Running { holder: session }, _) if holder.as_ref() == Some(session) => {
            chain.wake = lease_wake(&ticket);
            return true;
        }
        _ => {}
    }
    if let Some(holder) = holder {
        let until = match chain.phase {
            Phase::Waiting { until } => until,
            _ => Instant::now() + engine.outside_wait,
        };
        if Instant::now() >= until {
            skip_rest(state, &entry, &key.1, chain, &holder, engine.outside_wait);
            return false;
        }
        chain.phase = Phase::Waiting { until };
        chain.wake = Some(lease_wake(&ticket).map_or(until, |lease| lease.min(until)));
        return true;
    }
    start_next(state, &entry, engine, key, chain, &ticket)
}

/// Start the chain's next rule whose search still matches the ticket; a rule that no longer
/// matches, or cannot start, notes why and the next one is tried. False when none is left.
fn start_next(
    state: &AppState,
    entry: &crate::multistore::StoreEntry,
    engine: &Engine,
    key: &ChainKey,
    chain: &mut Chain,
    ticket: &hotsheet_model::Ticket,
) -> bool {
    let Some((reference, project_root, settings)) = checkout_for(state, entry.store.root()) else {
        return false;
    };
    let group_names = GroupRegistry::for_checkout(&project_root).names().ok();
    let total = chain.rules.len();
    while chain.next < total {
        let index = chain.next;
        chain.next += 1;
        let rule = &chain.rules[index];
        let position = (total > 1).then_some((index + 1, total));
        let label = rule_label(rule.name.trim(), position);
        if index > 0
            && !rule_matches(
                rule,
                ticket,
                time::OffsetDateTime::now_utc(),
                group_names.as_ref(),
            )
        {
            add_note(
                state,
                entry,
                &ticket.id,
                format!("Automation rule {} skipped this ticket", rule.name.trim()),
                format!(
                    "Automation rule {label} no longer matches this ticket after the earlier \
rules, so it started no session."
                ),
            );
            continue;
        }
        let Some(request) =
            session_request(state, entry, &reference, &settings, rule, ticket, position)
        else {
            continue;
        };
        let Some(sender) = engine.sender.upgrade() else {
            return false;
        };
        // Built only for a real launch, so a report always belongs to the rule now starting.
        let finished = Finished {
            sender: Some((*sender).clone()),
            store: key.0.clone(),
            id: key.1,
        };
        (engine.launch)(request, finished);
        chain.phase = Phase::Starting;
        chain.wake = None;
        return true;
    }
    false
}

/// The rules left when an outside claim outlasted the wait each note that they did not run.
fn skip_rest(
    state: &AppState,
    entry: &crate::multistore::StoreEntry,
    id: &Ulid,
    chain: &Chain,
    holder: &str,
    waited: Duration,
) {
    let total = chain.rules.len();
    let minutes = waited.as_secs().div_ceil(60);
    for (index, rule) in chain.rules.iter().enumerate().skip(chain.next) {
        let label = rule_label(rule.name.trim(), (total > 1).then_some((index + 1, total)));
        add_note(
            state,
            entry,
            id,
            format!("Automation rule {} skipped this ticket", rule.name.trim()),
            format!(
                "Automation rule {label} started no session: `{holder}` held this ticket's \
claim for more than {minutes} minutes after the earlier rules."
            ),
        );
    }
}

/// Whether the ticket's work is over, so its chain ends: completed, verified, archived, deleted,
/// moved, or closed.
fn has_ended(ticket: &hotsheet_model::Ticket) -> bool {
    matches!(
        ticket.status,
        Status::Completed | Status::Verified | Status::Archive | Status::Deleted | Status::Moved
    ) || ticket.closed_at.is_some()
}

/// The worker holding the ticket's live claim, if any.
fn live_holder(ticket: &hotsheet_model::Ticket) -> Option<String> {
    let now = crate::now();
    ticket.claimed_by.clone().filter(|_| {
        ticket
            .claim_lease_expires_at
            .as_ref()
            .is_none_or(|expires| expires.is_after(&now))
    })
}

/// Just after the ticket's claim lease expires, when the chain looks again without an event.
fn lease_wake(ticket: &hotsheet_model::Ticket) -> Option<Instant> {
    let expires = ticket.claim_lease_expires_at.as_ref()?.instant()?;
    let left = expires - time::OffsetDateTime::now_utc();
    let left = Duration::try_from(left).unwrap_or(Duration::ZERO);
    Some(Instant::now() + left + Duration::from_secs(1))
}

/// A rule's name for notes, bold, with its place in the chain when more than one rule matched.
fn rule_label(name: &str, position: Option<(usize, usize)>) -> String {
    match position {
        Some((index, total)) => format!("**{name}** (rule {index} of {total})"),
        None => format!("**{name}**"),
    }
}

/// The launcher request for a rule's AI session on one ticket, or `None` after recording on the
/// ticket why it cannot start.
fn session_request(
    state: &AppState,
    entry: &crate::multistore::StoreEntry,
    reference: &str,
    settings: &Settings,
    rule: &AutomationRule,
    ticket: &hotsheet_model::Ticket,
    position: Option<(usize, usize)>,
) -> Option<SessionRequest> {
    let (command, prompt, mode) = match &rule.action {
        RuleAction::Instructions { instructions, mode } => {
            (SessionCommand::Instructions, instructions.clone(), *mode)
        }
        RuleAction::Session { command_id, mode } => {
            let command = hotsheet_ticketing::commands::from_settings(settings)
                .ok()
                .and_then(|commands| {
                    commands.into_iter().find(|command| {
                        command.id == *command_id && command.kind == CommandKind::Ai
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
                        "Automation rule {} could not start an AI session: the project has no AI command `{command_id}`.",
                        rule_label(rule.name.trim(), position),
                    ),
                );
                return None;
            };
            (
                SessionCommand::Saved {
                    id: command.id.clone(),
                    title: command.title.trim().to_owned(),
                },
                command.prompt.unwrap_or_default(),
                *mode,
            )
        }
    };
    let qualified = format!(
        "{}:{}",
        crate::multistore::store_url_id(&entry.store),
        ticket.id
    );
    let terminal = mode == SessionMode::Terminal;
    let prompt = session_prompt(&prompt, rule, &ticket.slug, &qualified, terminal);
    Some(SessionRequest {
        reference: reference.to_owned(),
        rule_id: rule.id.clone(),
        rule_name: rule.name.trim().to_owned(),
        command,
        ticket_id: qualified,
        ticket_slug: ticket.slug.clone(),
        tool: rule.ai_tool.clone(),
        prompt,
        terminal,
        position,
    })
}

/// The turn a rule's session receives: the rule's instructions or its command's prompt, applied
/// to the matched ticket. No rule session holds a claim, in the background (HS2-0AK8SE) or in a
/// `terminal` (HS2-8Y3M16), so it claims only before the ticket's actual work; Hot Sheet releases
/// its claim when its turn ends or its terminal closes.
pub(crate) fn session_prompt(
    command_prompt: &str,
    rule: &AutomationRule,
    slug: &str,
    qualified_id: &str,
    terminal: bool,
) -> String {
    let command_prompt = command_prompt.trim();
    let end = if terminal {
        "this terminal closes"
    } else {
        "this turn ends"
    };
    let target = format!(
        "Automation rule \"{}\" matched the new ticket {slug} (qualified id {qualified_id}). Apply \
this to that exact ticket: read its full details and notes before acting. Hot Sheet holds no \
claim on the ticket for this AI session, so a worker can claim it while you run. A change that \
only prepares the ticket (its milestone, tags, fields or notes) needs no claim and leaves its \
status as it is. Before beginning the ticket's actual work, claim it, which starts it; if someone \
else holds its claim, leave the work to them. Hot Sheet releases this session's claim when \
{end}.",
        rule.name.trim().replace('"', "'")
    );
    if command_prompt.is_empty() {
        format!("$hotsheet {target}")
    } else {
        format!("{command_prompt}\n\n{target}")
    }
}

/// How long a ticket's chain waits for a rule session to end (a background turn, HS2-0AK8SE, or
/// a terminal's exit, HS2-8Y3M16) before it moves on: the launch claim's lease this wait replaced.
pub const RULE_TURN_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Start the session through the AI command delivery path and record the outcome on the ticket.
/// Whether the session holds the ticket's claim, which none does: a background session's launch
/// claim is released before its turn (HS2-0AK8SE), a terminal session's before its terminal opens
/// (HS2-8Y3M16). This returns once the turn has ended or the terminal has exited, or after
/// [`RULE_TURN_LIMIT`], so the chain's next rule waits for the session; a claim the session took
/// for itself and still holds then makes the chain wait for its release.
async fn start_session(state: &AppState, request: SessionRequest) -> bool {
    let (start, done): (_, Option<BoxFuture<'static, ()>>) = if request.terminal {
        let claim_note = format!("Automation rule {}", request.rule_name);
        crate::routes::ticket_terminals::start_ai_terminal_for_ticket(
            state,
            crate::routes::ticket_terminals::TicketTerminalStart {
                reference: &request.reference,
                command: request.source(),
                ticket_id: &request.ticket_id,
                ticket_slug: &request.ticket_slug,
                tool: request.tool.as_deref(),
                prompt: &request.prompt,
                claim_note: &claim_note,
            },
        )
        .await
    } else {
        let (start, turn) = crate::routes::command_schedules::start_ai_session_for_ticket(
            state,
            &request.reference,
            request.source(),
            &request.ticket_id,
            &request.ticket_slug,
            request.tool.as_deref(),
            &request.prompt,
        )
        .await;
        let turn = turn.map(|turn| -> BoxFuture<'static, ()> {
            Box::pin(async move {
                let _ = turn.await; // reason: a lost waiter ends the rule's turn all the same
            })
        });
        (start, turn)
    };
    note_start(state, &request, start).await;
    if let Some(done) = done {
        // A session past the limit ends this rule's turn all the same; a terminal keeps running.
        let _ = tokio::time::timeout(RULE_TURN_LIMIT, done).await;
    }
    false
}

/// Note on the ticket whether the rule's session started.
async fn note_start(
    state: &AppState,
    request: &SessionRequest,
    start: crate::routes::command_schedules::TicketSessionStart,
) {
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
    let runs = request.runs();
    let (summary, text) = match start {
        crate::routes::command_schedules::TicketSessionStart::Started { tool } => (
            format!(
                "Automation rule {} started an AI session",
                request.rule_name
            ),
            format!(
                "Automation rule {} started an AI session ({tool}) {place} {runs} for this ticket.",
                request.rule_label()
            ),
        ),
        crate::routes::command_schedules::TicketSessionStart::Failed { reason } => (
            format!(
                "Automation rule {} could not start a session",
                request.rule_name
            ),
            format!(
                "Automation rule {} could not start an AI session {place} {runs} (`{reason}`).",
                request.rule_label()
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
        on_behalf_of: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Duration;

    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    use axum::extract::State;

    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata};

    struct Harness {
        _dir: tempfile::TempDir,
        state: AppState,
        entry: crate::multistore::StoreEntry,
        code: PathBuf,
        launches: Arc<Mutex<Vec<SessionRequest>>>,
        /// Each recorded launch's start report, by ticket slug, until the test reports it.
        finishers: Arc<Mutex<Vec<(String, Finished)>>>,
        subscriber: tokio::task::JoinHandle<()>,
    }

    impl Harness {
        /// Report the start outcome of `slug`'s pending launch (HS2-EW11CA).
        fn finish(&self, slug: &str, started: bool) {
            let mut finishers = self.finishers.lock().unwrap();
            let index = finishers
                .iter()
                .position(|(pending, _)| pending == slug)
                .expect("a pending launch for the ticket");
            finishers.remove(index).1.report(started);
        }
    }

    /// A served Git store linked to a registered checkout, with the rules running on a launcher
    /// that records every session request.
    fn harness() -> Harness {
        harness_with(|_, state| state)
    }

    /// [`harness`], with `configure` adjusting the server state before the rules start.
    fn harness_with(configure: impl FnOnce(&Path, AppState) -> AppState) -> Harness {
        harness_waiting(OUTSIDE_CLAIM_WAIT, configure)
    }

    /// [`harness_with`], with chains giving up on an outside claim after `outside_wait`.
    fn harness_waiting(
        outside_wait: Duration,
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
        let launches = Arc::new(Mutex::new(Vec::new()));
        let finishers = Arc::new(Mutex::new(Vec::new()));
        let (launched, finishing) = (launches.clone(), finishers.clone());
        let subscriber = spawn_engine(
            state.clone(),
            Arc::new(move |request: SessionRequest, finished: Finished| {
                finishing
                    .lock()
                    .unwrap()
                    .push((request.ticket_slug.clone(), finished));
                launched.lock().unwrap().push(request);
            }),
            outside_wait,
        );
        Harness {
            _dir: dir,
            state,
            entry,
            code,
            launches,
            finishers,
            subscriber,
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

    async fn wait_for(mut done: impl FnMut() -> bool) -> bool {
        for _ in 0..200 {
            if done() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// HS2-V34WMB: an instructions rule (including one saved under the legacy `triage` kind)
    /// starts an AI session for each matching new ticket whose prompt is the rule's own
    /// instructions, so the session can do any work; there is no field list or JSON reply. A
    /// later matching rule runs after the first one's session (HS2-EW11CA), a disabled rule and an
    /// unmatched ticket start nothing, and later edits never start another session.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_v34wmb_instructions_rule_starts_a_session_with_its_instructions() {
        let harness = harness();
        set_commands(&harness);
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "off", "name": "Disabled", "enabled": false,
                 "action": {"kind": "instructions", "instructions": "Never runs."}},
                {"id": "intake", "name": "Intake UX review", "when": "tag:ux-review",
                 "ai_tool": "claude",
                 "action": {"kind": "triage",
                            "instructions": "If this is a UX Review intake ticket, do the intake work right away."}},
                {"id": "ux", "name": "UX intake command", "when": "tag:ux-review",
                 "action": {"kind": "session", "command_id": "ux-intake"}}
            ]),
        );
        let first = create(&harness, "First UX report", &["ux-review"]);
        let second = create(&harness, "Second UX report", &["ux-review"]);
        let other = create(&harness, "Unrelated", &[]);
        harness.state.changed_in(&harness.entry, "created", &first);
        harness.state.changed_in(&harness.entry, "changed", &second);
        harness.state.changed_in(&harness.entry, "created", &other);
        assert!(
            wait_for(|| harness.launches.lock().unwrap().len() == 2).await,
            "both matching tickets started their first rule's session"
        );
        let launches = harness.launches.lock().unwrap().clone();
        for ticket in [&first, &second] {
            let launch = launches
                .iter()
                .find(|launch| launch.ticket_slug == ticket.slug)
                .unwrap();
            assert_eq!(launch.rule_id, "intake");
            assert_eq!(launch.rule_name, "Intake UX review");
            assert_eq!(launch.command, SessionCommand::Instructions);
            assert_eq!(launch.tool.as_deref(), Some("claude"));
            assert!(!launch.terminal, "background by default");
            assert!(launch.prompt.starts_with(
                "If this is a UX Review intake ticket, do the intake work right away.\n\n"
            ));
            assert!(launch.prompt.contains(&ticket.slug));
            assert!(
                !launch.prompt.contains("JSON"),
                "no reply format is imposed"
            );
            assert_eq!(launch.position, Some((1, 2)));
        }
        // HS2-EW11CA: the second matching rule waits for the first session, then runs.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(harness.launches.lock().unwrap().len(), 2);
        harness.finish(&first.slug, false);
        harness.finish(&second.slug, false);
        assert!(wait_for(|| harness.launches.lock().unwrap().len() == 4).await);
        let launches = harness.launches.lock().unwrap().clone();
        for ticket in [&first, &second] {
            let later = launches
                .iter()
                .filter(|launch| launch.ticket_slug == ticket.slug)
                .nth(1)
                .unwrap();
            assert_eq!(later.rule_id, "ux");
            assert_eq!(later.position, Some((2, 2)));
            assert_eq!(notes_with(&harness, &ticket.id, "also matched"), 0);
            harness.finish(&ticket.slug, false);
        }
        assert!(
            launches
                .iter()
                .all(|launch| launch.ticket_slug != other.slug),
            "an unmatched ticket starts nothing"
        );
        let untouched = harness.entry.store.read_ticket(&other.id).unwrap();
        assert!(untouched.notes.is_empty());

        // Later edits, including the session's own, never start another session.
        harness.state.changed_in(&harness.entry, "updated", &first);
        harness.state.changed_in(&harness.entry, "changed", &second);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert_eq!(harness.launches.lock().unwrap().len(), 4);
    }

    /// HS2-QX5JWW: a ticket offered to the rules before a restart is not offered again when a
    /// later write reports it (docs/39 §39.2 "Restart"), while a ticket created after the restart
    /// still is. The second engine stands for the next server run on the same store.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_qx5jww_a_restart_does_not_offer_a_ticket_to_the_rules_again() {
        let mut harness = harness();
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "intake", "name": "Intake",
                 "action": {"kind": "instructions", "instructions": "Do the intake."}}
            ]),
        );
        let offered = create(&harness, "Offered before the restart", &[]);
        harness
            .state
            .changed_in(&harness.entry, "created", &offered);
        assert!(wait_for(|| harness.launches.lock().unwrap().len() == 1).await);
        harness.finish(&offered.slug, false);
        assert!(
            crate::automation_offered::OfferedRecord::path(&harness.entry.store).exists(),
            "the offer is recorded on disk"
        );

        // HS2-QJ0P9Q: finish stopping the first subscriber before announcing either write.
        harness.subscriber.abort();
        assert!((&mut harness.subscriber).await.unwrap_err().is_cancelled());

        // The next server run: a new engine with an empty in-memory set.
        let relaunched = Arc::new(Mutex::new(Vec::<String>::new()));
        let recording = relaunched.clone();
        drop(spawn_engine(
            harness.state.clone(),
            Arc::new(move |request: SessionRequest, finished: Finished| {
                recording.lock().unwrap().push(request.ticket_slug.clone());
                finished.report(false);
            }),
            OUTSIDE_CLAIM_WAIT,
        ));
        // An external write to the still-new ticket (a CLI note, a pull, the session's own write).
        harness
            .state
            .changed_in(&harness.entry, "changed", &offered);
        // A ticket created after the restart is still offered.
        let fresh = create(&harness, "Created after the restart", &[]);
        harness.state.changed_in(&harness.entry, "created", &fresh);
        assert!(wait_for(|| relaunched.lock().unwrap().contains(&fresh.slug)).await);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert!(
            !relaunched.lock().unwrap().contains(&offered.slug),
            "the ticket offered before the restart started no second session"
        );
    }

    /// HS2-V34WMB: an instructions rule saved with `mode: terminal` asks for a new terminal.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_v34wmb_instructions_rule_can_open_a_terminal() {
        let harness = harness();
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "visible", "name": "Visible intake",
                 "action": {"kind": "instructions", "instructions": "Do it.", "mode": "terminal"}}
            ]),
        );
        let ticket = create(&harness, "Visible", &[]);
        harness.state.changed_in(&harness.entry, "created", &ticket);
        assert!(wait_for(|| harness.launches.lock().unwrap().len() == 1).await);
        let launch = harness.launches.lock().unwrap()[0].clone();
        assert!(launch.terminal);
        assert_eq!(launch.command, SessionCommand::Instructions);
    }

    fn set_built_ins(harness: &Harness, ids: &[&str]) {
        Settings::for_project(&harness.code)
            .set(
                hotsheet_ticketing::automation_built_ins::SETTING,
                serde_json::json!(ids),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
    }

    /// HS2-FK6PBA: the built-in rules are off by default, so a new ticket starts nothing until a
    /// project turns one on. Enabled built-ins then run first, in their fixed order and with
    /// Hot Sheet's instructions in a background session, before the project's own rules, through
    /// the same chain. A ticket is offered once, so turning another built-in on later, or a later
    /// edit, never starts a session for it again.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_fk6pba_built_in_rules_run_only_when_enabled_and_once() {
        use hotsheet_ticketing::automation_built_ins::{
            CHECK_CATEGORY, CHOOSE_MILESTONE, FIND_RELATED, built_in,
        };
        let harness = harness();
        let unconfigured = create(&harness, "Before any rule is on", &[]);
        harness
            .state
            .changed_in(&harness.entry, "created", &unconfigured);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert!(
            harness.launches.lock().unwrap().is_empty(),
            "every built-in is off by default"
        );

        set_rules(
            &harness,
            serde_json::json!([
                {"id": "own", "name": "Own rule",
                 "action": {"kind": "instructions", "instructions": "Do the project's thing."}}
            ]),
        );
        // Listed out of order; they run in the built-ins' own order.
        set_built_ins(&harness, &[CHECK_CATEGORY, CHOOSE_MILESTONE]);
        let ticket = create(&harness, "Fresh", &[]);
        harness.state.changed_in(&harness.entry, "created", &ticket);
        assert!(wait_for(|| launched_rules(&harness, &ticket).len() == 1).await);
        let first = harness.launches.lock().unwrap()[0].clone();
        let milestone = built_in(CHOOSE_MILESTONE).unwrap();
        assert_eq!(first.rule_id, CHOOSE_MILESTONE);
        assert_eq!(first.rule_name, milestone.name);
        assert_eq!(first.command, SessionCommand::Instructions);
        assert!(!first.terminal, "built-ins run in the background");
        assert_eq!(first.tool, None, "with the project's AI tools in order");
        assert!(
            first
                .prompt
                .starts_with(&format!("{}\n\n", milestone.instructions))
        );
        assert_eq!(first.position, Some((1, 3)));
        harness.finish(&ticket.slug, false);
        assert!(wait_for(|| launched_rules(&harness, &ticket).len() == 2).await);
        harness.finish(&ticket.slug, false);
        assert!(wait_for(|| launched_rules(&harness, &ticket).len() == 3).await);
        assert_eq!(
            launched_rules(&harness, &ticket),
            [CHOOSE_MILESTONE, CHECK_CATEGORY, "own"]
        );
        harness.finish(&ticket.slug, false);

        // Turning another built-in on, then editing the ticket, offers it to nothing again.
        set_built_ins(&harness, &[CHOOSE_MILESTONE, CHECK_CATEGORY, FIND_RELATED]);
        harness.state.changed_in(&harness.entry, "updated", &ticket);
        harness
            .state
            .changed_in(&harness.entry, "changed", &unconfigured);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert_eq!(launched_rules(&harness, &ticket).len(), 3);
        assert!(launched_rules(&harness, &unconfigured).is_empty());
    }

    /// HS2-RTPZFT: no rules, or only disabled rules, start nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_rtpzft_no_enabled_rule_starts_nothing() {
        let harness = harness();
        let none = create(&harness, "No rules", &[]);
        harness.state.changed_in(&harness.entry, "created", &none);
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "off", "name": "Off", "enabled": false,
                 "action": {"kind": "instructions", "instructions": "Sort it."}}
            ]),
        );
        let ticket = create(&harness, "Disabled rule", &[]);
        harness.state.changed_in(&harness.entry, "created", &ticket);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert!(harness.launches.lock().unwrap().is_empty());
        assert!(
            harness
                .entry
                .store
                .read_ticket(&ticket.id)
                .unwrap()
                .notes
                .is_empty()
        );
    }

    /// Claim `ticket` for `worker` with a lease of `lease`, as a session or a person would.
    fn claim_for(
        harness: &Harness,
        ticket: &hotsheet_model::Ticket,
        worker: &str,
        lease: Duration,
    ) {
        let now = crate::now();
        let expires = hotsheet_model::Timestamp::from_datetime(
            time::OffsetDateTime::now_utc() + time::Duration::try_from(lease).unwrap(),
        );
        let claimed = ops::claim_with_options(
            &harness.entry.store,
            &ticket.id,
            &now,
            expires,
            worker,
            None,
            None,
            ops::ClaimStart::Keep,
            None,
        )
        .unwrap();
        harness
            .state
            .changed_in(&harness.entry, "claimed", &claimed);
    }

    fn release_for(harness: &Harness, ticket: &hotsheet_model::Ticket, worker: &str) {
        let released = ops::release(
            &harness.entry.store,
            &ticket.id,
            crate::now(),
            worker,
            false,
        )
        .unwrap();
        harness
            .state
            .changed_in(&harness.entry, "released", &released);
    }

    fn patch(harness: &Harness, ticket: &hotsheet_model::Ticket, patch: ops::TicketPatch) {
        let updated = ops::update(&harness.entry.store, &ticket.id, crate::now(), patch).unwrap();
        harness
            .state
            .changed_in(&harness.entry, "updated", &updated);
    }

    fn launched_rules(harness: &Harness, ticket: &hotsheet_model::Ticket) -> Vec<String> {
        harness
            .launches
            .lock()
            .unwrap()
            .iter()
            .filter(|launch| launch.ticket_slug == ticket.slug)
            .map(|launch| launch.rule_id.clone())
            .collect()
    }

    /// HS2-EW11CA: every matching rule runs, in order, one at a time. The next rule waits while the
    /// previous rule's session holds the claim, even across the session's own edits; a later rule
    /// whose search no longer matches notes that and is passed over; a session reported as
    /// holding the claim keeps its turn until that claim is released (the default launcher's
    /// sessions report holding none once they end, HS2-0AK8SE, HS2-8Y3M16).
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_ew11ca_rules_run_in_order_after_each_session_releases() {
        let harness = harness();
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "first", "name": "Determine milestone",
                 "action": {"kind": "instructions", "instructions": "Pick a milestone."}},
                {"id": "second", "name": "Triage", "when": "tag:triage",
                 "action": {"kind": "instructions", "instructions": "Triage it."}},
                {"id": "third", "name": "Visible review",
                 "action": {"kind": "instructions", "instructions": "Review it.", "mode": "terminal"}}
            ]),
        );
        let ticket = create(&harness, "Chained", &["triage"]);
        harness.state.changed_in(&harness.entry, "created", &ticket);
        assert!(wait_for(|| harness.launches.lock().unwrap().len() == 1).await);
        assert_eq!(harness.launches.lock().unwrap()[0].position, Some((1, 3)));
        claim_for(&harness, &ticket, "session-one", Duration::from_secs(1800));
        harness.finish(&ticket.slug, true);
        // The session's own edit (removing the tag) does not end its turn.
        patch(
            &harness,
            &ticket,
            ops::TicketPatch {
                tags: Some(Vec::new()),
                ..ops::TicketPatch::default()
            },
        );
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(launched_rules(&harness, &ticket), ["first"]);
        release_for(&harness, &ticket, "session-one");
        assert!(wait_for(|| launched_rules(&harness, &ticket).len() == 2).await);
        assert_eq!(launched_rules(&harness, &ticket), ["first", "third"]);
        assert_eq!(
            notes_with(
                &harness,
                &ticket.id,
                "**Triage** (rule 2 of 3) no longer matches"
            ),
            1
        );
        let third = harness.launches.lock().unwrap()[1].clone();
        assert!(third.terminal);
        assert_eq!(third.position, Some((3, 3)));
        // A claim the session holds keeps the turn until its release; then the chain is done.
        claim_for(
            &harness,
            &ticket,
            "claude-terminal-1",
            Duration::from_secs(1800),
        );
        harness.finish(&ticket.slug, true);
        tokio::time::sleep(Duration::from_millis(300)).await;
        release_for(&harness, &ticket, "claude-terminal-1");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(launched_rules(&harness, &ticket).len(), 2);
    }

    /// HS2-EW11CA: a rule whose session fails to start leaves its note and the chain continues; a
    /// ticket completed by an earlier rule ends the chain without further rules or notes.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_ew11ca_a_failure_continues_and_an_ended_ticket_stops_the_chain() {
        let harness = harness();
        set_commands(&harness);
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "a", "name": "A", "action": {"kind": "instructions", "instructions": "A."}},
                {"id": "gone", "name": "Missing", "action": {"kind": "session", "command_id": "nope"}},
                {"id": "b", "name": "B", "action": {"kind": "instructions", "instructions": "B."}},
                {"id": "c", "name": "C", "action": {"kind": "instructions", "instructions": "C."}}
            ]),
        );
        let ticket = create(&harness, "Chained", &[]);
        harness.state.changed_in(&harness.entry, "created", &ticket);
        assert!(wait_for(|| harness.launches.lock().unwrap().len() == 1).await);
        harness.finish(&ticket.slug, false);
        assert!(wait_for(|| launched_rules(&harness, &ticket).len() == 2).await);
        assert_eq!(launched_rules(&harness, &ticket), ["a", "b"]);
        assert_eq!(
            notes_with(
                &harness,
                &ticket.id,
                "**Missing** (rule 2 of 4) could not start an AI session: the project has no AI command `nope`"
            ),
            1
        );
        patch(
            &harness,
            &ticket,
            ops::TicketPatch {
                status: Some(Status::Completed),
                ..ops::TicketPatch::default()
            },
        );
        harness.finish(&ticket.slug, false);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(launched_rules(&harness, &ticket), ["a", "b"]);
        assert_eq!(notes_with(&harness, &ticket.id, "**C**"), 0);
    }

    /// HS2-EW11CA: a claim someone else holds between rules makes the chain wait; its release
    /// resumes the chain, and a claim held past the wait makes each remaining rule note that it
    /// did not run. A session whose lease lapses without a release event ends its turn at expiry.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_ew11ca_an_outside_claim_waits_then_resumes_or_gives_up() {
        let harness = harness_waiting(Duration::from_secs(2), |_, state| state);
        set_rules(
            &harness,
            serde_json::json!([
                {"id": "a", "name": "A", "action": {"kind": "instructions", "instructions": "A."}},
                {"id": "b", "name": "B", "action": {"kind": "instructions", "instructions": "B."}},
                {"id": "c", "name": "C", "action": {"kind": "instructions", "instructions": "C."}}
            ]),
        );
        let resumed = create(&harness, "Resumed", &[]);
        let held = create(&harness, "Held", &[]);
        let lapsed = create(&harness, "Lapsed", &[]);
        for ticket in [&resumed, &held, &lapsed] {
            harness.state.changed_in(&harness.entry, "created", ticket);
        }
        assert!(wait_for(|| harness.launches.lock().unwrap().len() == 3).await);

        claim_for(&harness, &resumed, "person", Duration::from_secs(1800));
        harness.finish(&resumed.slug, false);
        claim_for(&harness, &held, "person", Duration::from_secs(1800));
        harness.finish(&held.slug, false);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(launched_rules(&harness, &resumed), ["a"]);
        release_for(&harness, &resumed, "person");
        assert!(wait_for(|| launched_rules(&harness, &resumed) == ["a", "b"]).await);

        // No event arrives for `held` or `lapsed`: their wake times move them on.
        claim_for(&harness, &lapsed, "session-a", Duration::from_secs(1));
        harness.finish(&lapsed.slug, true);
        assert!(wait_for(|| launched_rules(&harness, &lapsed) == ["a", "b"]).await);
        assert!(
            wait_for(|| notes_with(&harness, &held.id, "held this ticket's claim") == 2).await,
            "each remaining rule notes that it did not run"
        );
        assert_eq!(
            notes_with(
                &harness,
                &held.id,
                "**B** (rule 2 of 3) started no session: `person` held this ticket's claim"
            ),
            1
        );
        assert_eq!(launched_rules(&harness, &held), ["a"]);
    }

    #[test]
    fn hs2_v34wmb_rule_command_is_an_ai_command_named_for_the_rule() {
        let command = rule_command("intake", "Intake UX review");
        assert_eq!(command.id, "automation-rule-intake");
        assert_eq!(command.title, "Intake UX review");
        assert_eq!(command.kind, CommandKind::Ai);
        assert!(command.prompt.is_none() && command.tool.is_none());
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
    /// with the command's prompt applied to that ticket and the rule's tool; a later matching rule
    /// launches after the first one's session (HS2-EW11CA), and an unmatched ticket's own rule
    /// still does.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_dfc0t3_session_rule_launches_the_command_for_each_match() {
        let harness = harness();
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
        assert_eq!(
            ux.command,
            SessionCommand::Saved {
                id: "ux-intake".into(),
                title: "Process UX review intake".into()
            }
        );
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
        assert_eq!(
            rest.position, None,
            "one matching rule has no chain position"
        );
        harness.finish(&first.slug, false);
        assert!(wait_for(|| harness.launches.lock().unwrap().len() == 3).await);
        let second = harness.launches.lock().unwrap()[2].clone();
        assert_eq!(
            (second.ticket_slug.as_str(), second.rule_id.as_str()),
            (first.slug.as_str(), "again")
        );
        assert_eq!(second.position, Some((2, 2)));
    }

    /// HS2-DFC0T3: a rule naming a missing or shell command never launches; each leaves one
    /// explaining note. HS2-NEHY0F: a terminal rule launches, asking for a new terminal.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_dfc0t3_unstartable_session_rules_note_why() {
        let harness = harness();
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
        let harness = harness();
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
                command: SessionCommand::Saved {
                    id: "ux-intake".into(),
                    title: "Process UX review intake".into(),
                },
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
                position: None,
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

    /// HS2-V34WMB: an instructions rule's background session goes through the same AI command
    /// delivery; without its AI tool it starts nothing, leaves the ticket unclaimed, and notes
    /// why, naming the rule's instructions.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_v34wmb_real_instructions_launch_without_a_tool_notes_the_failure() {
        let harness = harness();
        let ticket = create(&harness, "Intake without a tool", &["ux-review"]);
        let reference = harness.state.checkout_registry.list().unwrap()[0]
            .id
            .clone();
        start_session(
            &harness.state,
            SessionRequest {
                reference,
                rule_id: "intake".into(),
                rule_name: "Intake UX review".into(),
                command: SessionCommand::Instructions,
                ticket_id: format!(
                    "{}:{}",
                    crate::multistore::store_url_id(&harness.entry.store),
                    ticket.id
                ),
                ticket_slug: ticket.slug.clone(),
                // A tool no machine has, so the test never drives a real installed AI tool.
                tool: Some("hs2-v34wmb-missing-tool".into()),
                prompt: "Do the intake work.".into(),
                terminal: false,
                position: None,
            },
        )
        .await;
        assert_eq!(
            notes_with(
                &harness,
                &ticket.id,
                "could not start an AI session in the background with the rule's instructions (`ai_provider_unavailable`)"
            ),
            1
        );
        let after = harness.entry.store.read_ticket(&ticket.id).unwrap();
        assert!(after.claimed_by.is_none());
        assert_eq!(after.status, Status::NotStarted);
        assert!(harness.state.commands.list_all().is_empty());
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
        harness_with(move |dir, state| {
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
        })
    }

    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    fn terminal_request(harness: &Harness, ticket: &hotsheet_model::Ticket) -> SessionRequest {
        SessionRequest {
            reference: harness.state.checkout_registry.list().unwrap()[0]
                .id
                .clone(),
            rule_id: "ux".into(),
            rule_name: "UX intake".into(),
            command: SessionCommand::Saved {
                id: "ux-intake".into(),
                title: "Process UX review intake".into(),
            },
            ticket_id: format!(
                "{}:{}",
                crate::multistore::store_url_id(&harness.entry.store),
                ticket.id
            ),
            ticket_slug: ticket.slug.clone(),
            tool: None,
            prompt: "Split it into tickets.".into(),
            terminal: true,
            position: None,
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

    /// HS2-8Y3M16: start a terminal rule's session in the background of the test and wait for its
    /// terminal to be announced to every client. Returns the running session, which ends only
    /// once the terminal exits, and the terminal's id.
    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    async fn open_rule_terminal(
        harness: &Harness,
        request: SessionRequest,
    ) -> (tokio::task::JoinHandle<bool>, String) {
        let (_, native_id) = request.ticket_id.split_once(':').unwrap();
        let ticket_id: Ulid = native_id.parse().unwrap();
        let mut events = harness.state.subscribe();
        let state = harness.state.clone();
        let mut session = tokio::spawn(async move { start_session(&state, request).await });
        let id = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::select! {
                result = &mut session => {
                    let ticket = harness.entry.store.read_ticket(&ticket_id).unwrap();
                    let notes: Vec<_> = ticket.notes.iter().map(|note| &note.text).collect();
                    panic!("the rule ended before opening its terminal ({result:?}): {notes:?}");
                },
                id = async {
                    loop {
                        match events.recv().await {
                            Ok(event) if event.kind == "terminal_ai_connection" => return event.id,
                            Ok(_) | Err(RecvError::Lagged(_)) => {}
                            Err(RecvError::Closed) => panic!("the change bus closed"),
                        }
                    }
                } => id,
            }
        })
        .await
        .expect("open drawers are told to list the terminal");
        (session, id)
    }

    /// HS2-8Y3M16: close terminal `id` and wait for its rule session to end, which it does only
    /// once the terminal has exited; the session reports that it holds no claim.
    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    async fn close_rule_terminal(
        harness: &Harness,
        session: tokio::task::JoinHandle<bool>,
        id: &str,
    ) {
        crate::kill_terminal(
            State(harness.state.clone()),
            axum::extract::Path(id.to_owned()),
        )
        .await
        .unwrap();
        let holding = tokio::time::timeout(Duration::from_secs(10), session)
            .await
            .expect("the rule session ends when its terminal exits")
            .unwrap();
        assert!(!holding, "a terminal rule session holds no claim");
    }

    /// HS2-NEHY0F: a terminal rule opens a new AI terminal in the checkout for a tool that takes
    /// its first prompt at launch: the prompt is on the tool's command line, the tab is named for
    /// the command and the ticket, and the note says so. HS2-8Y3M16: the session holds no claim
    /// while its terminal is open, and its turn in the chain ends when the terminal closes.
    // A `#!/bin/sh` stand-in for an installed AI tool: Unix only (HS2-6EW369).
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_nehy0f_a_terminal_rule_opens_a_named_ai_terminal_with_the_prompt() {
        let harness = terminal_harness("hs2-nehy0f-launch", true);
        set_commands(&harness);
        let ticket = create(&harness, "Intake in a terminal", &["ux-review"]);
        let (session, id) = open_rule_terminal(&harness, terminal_request(&harness, &ticket)).await;
        let after = harness.entry.store.read_ticket(&ticket.id).unwrap();
        assert_eq!(after.claimed_by, None);
        // HS2-QZVKDV: the rule's fence claim did not start the ticket.
        assert_eq!(after.status, Status::NotStarted);
        assert_eq!(
            recorded(&harness, &id).await,
            ["--synthetic", "--prompt", "Split it into tickets."]
        );
        assert_eq!(
            terminal_named(&harness, &id).await.as_deref(),
            Some(format!("Process UX review intake · {}", ticket.slug).as_str())
        );
        assert!(
            wait_for(|| notes_with(
                &harness,
                &ticket.id,
                "started an AI session (hs2-nehy0f-launch) in a new terminal"
            ) == 1)
            .await
        );
        assert!(
            !session.is_finished(),
            "the turn lasts while the terminal is open"
        );
        close_rule_terminal(&harness, session, &id).await;
    }

    /// HS2-V34WMB: an instructions rule's terminal session runs the rule's own instructions
    /// with the project's tools: the tab is named for the rule, the tool gets the instructions as
    /// its first prompt, and no saved command's run history changes. HS2-8Y3M16: the ticket is
    /// left unclaimed.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_v34wmb_an_instructions_rule_opens_a_terminal_with_its_instructions() {
        let harness = terminal_harness("hs2-v34wmb-launch", true);
        let ticket = create(&harness, "Intake by instructions", &["ux-review"]);
        let request = SessionRequest {
            rule_id: "intake".into(),
            rule_name: "Intake UX review".into(),
            command: SessionCommand::Instructions,
            prompt: "Do the intake work.".into(),
            ..terminal_request(&harness, &ticket)
        };
        let (session, id) = open_rule_terminal(&harness, request).await;
        let after = harness.entry.store.read_ticket(&ticket.id).unwrap();
        assert_eq!(after.claimed_by, None);
        assert_eq!(
            recorded(&harness, &id).await,
            ["--synthetic", "--prompt", "Do the intake work."]
        );
        assert_eq!(
            terminal_named(&harness, &id).await.as_deref(),
            Some(format!("Intake UX review · {}", ticket.slug).as_str())
        );
        assert!(
            wait_for(|| notes_with(
                &harness,
                &ticket.id,
                "started an AI session (hs2-v34wmb-launch) in a new terminal with the rule's instructions"
            ) == 1)
            .await
        );
        assert!(
            harness.state.commands.list_all().is_empty(),
            "a rule's instructions join no command's run history"
        );
        close_rule_terminal(&harness, session, &id).await;
    }

    /// HS2-FX8FZW: a named installed tool outside the saved order must open the terminal,
    /// for both instructions and saved-command rules. A missing named tool opens nothing.
    #[cfg(unix)] // synthetic executable plugins use a POSIX shell (HS2-6EW369)
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_fx8fzw_terminal_rule_honors_an_installed_tool_outside_the_order() {
        const DEFAULT: &str = "hs2-fx8fzw-default";
        const EXPLICIT: &str = "hs2-fx8fzw-explicit";
        let harness = harness_with(|dir, state| {
            let plugins = fake_terminal_tool(dir, DEFAULT, true);
            fake_terminal_tool(dir, EXPLICIT, true);
            state
                .with_plugin_dirs(vec![plugins])
                .with_ai_tool_discovery(Duration::from_secs(3600), |_, _, _| {
                    [DEFAULT, EXPLICIT]
                        .into_iter()
                        .map(|tool| hotsheet_plugins::AiToolDescriptor {
                            id: tool.into(),
                            display_name: tool.into(),
                            ..Default::default()
                        })
                        .collect()
                })
        });
        Settings::for_project(&harness.code)
            .set(
                "ai.defaults",
                serde_json::json!({"tool": [DEFAULT]}),
                hotsheet_ticketing::Scope::Local,
            )
            .unwrap();
        set_commands(&harness);
        for saved_command in [false, true] {
            let ticket = create(&harness, "Synthetic intake in a terminal", &["ux-review"]);
            let mut request = terminal_request(&harness, &ticket);
            if !saved_command {
                request.command = SessionCommand::Instructions;
            }
            request.tool = Some(EXPLICIT.into());
            let (session, id) = open_rule_terminal(&harness, request).await;
            assert_eq!(
                recorded(&harness, &id).await,
                ["--synthetic", "--prompt", "Split it into tickets."]
            );
            assert!(
                wait_for(|| notes_with(
                    &harness,
                    &ticket.id,
                    &format!("started an AI session ({EXPLICIT}) in a new terminal")
                ) == 1)
                .await
            );
            assert_eq!(
                notes_with(
                    &harness,
                    &ticket.id,
                    &format!("started an AI session ({DEFAULT})")
                ),
                0
            );
            let after = harness.entry.store.read_ticket(&ticket.id).unwrap();
            assert_eq!((after.status, after.claimed_by), (Status::NotStarted, None));
            close_rule_terminal(&harness, session, &id).await;
        }
        let ticket = create(
            &harness,
            "Synthetic intake with missing tool",
            &["ux-review"],
        );
        let request = SessionRequest {
            tool: Some("hs2-fx8fzw-missing".into()),
            ..terminal_request(&harness, &ticket)
        };
        start_session(&harness.state, request).await;
        assert_eq!(
            notes_with(&harness, &ticket.id, "`ai_provider_unavailable`"),
            1
        );
        let axum::Json(terminals) = crate::list_terminals(State(harness.state.clone())).await;
        assert!(terminals.is_empty());
        assert!(
            harness
                .entry
                .store
                .read_ticket(&ticket.id)
                .unwrap()
                .claimed_by
                .is_none()
        );
    }

    /// A push adapter standing in for a tool's session, recording each prompt.
    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    struct RecordingPush(Arc<Mutex<Vec<String>>>);

    #[cfg(unix)] // HS2-NEHY0F: used only by the Unix-only terminal tests
    impl hotsheet_ai_drive::session_push::SessionPush for RecordingPush {
        fn mechanism(&self) -> &'static str {
            "synthetic"
        }
        fn session_id(&self) -> Option<String> {
            None
        }
        fn message(
            &self,
            message: &hotsheet_ai_drive::session_push::PushMessage,
        ) -> Result<
            hotsheet_ai_drive::session_push::PushReceipt,
            hotsheet_ai_drive::session_push::PushError,
        > {
            if let hotsheet_ai_drive::session_push::PushMessage::Prompt { text, .. } = message {
                self.0.lock().unwrap().push(text.clone());
            }
            Ok(hotsheet_ai_drive::session_push::PushReceipt {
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
        let (session, id) = open_rule_terminal(&harness, terminal_request(&harness, &ticket)).await;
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
        close_rule_terminal(&harness, session, &id).await;
    }

    /// HS2-8Y3M16: a terminal rule session holds no work claim while its terminal is open. The
    /// launch claim only fenced the start (claim, then release, by the terminal's session worker,
    /// keeping the status); a worker's `claim` succeeds meanwhile; a claim the session then takes
    /// for itself is released when the terminal exits, which also ends the rule's turn.
    // A `#!/bin/sh` stand-in for an installed AI tool: Unix only (HS2-6EW369).
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_8y3m16_a_worker_claims_while_a_terminal_rule_session_is_open() {
        let harness = terminal_harness("hs2-8y3m16-open", true);
        set_commands(&harness);
        let ticket = create(&harness, "Milestone in a terminal", &["ux-review"]);
        let (session, id) = open_rule_terminal(&harness, terminal_request(&harness, &ticket)).await;
        let session_worker = format!("hs2-8y3m16-open-{id}");
        let after = harness.entry.store.read_ticket(&ticket.id).unwrap();
        assert_eq!(after.claimed_by, None);
        assert_eq!(after.status, Status::NotStarted);
        let fence: Vec<_> = after
            .claim_history
            .iter()
            .map(|event| (event.worker.clone(), event.kind))
            .collect();
        assert_eq!(
            fence,
            [
                (
                    session_worker.clone(),
                    hotsheet_model::ClaimEventKind::Claim
                ),
                (
                    session_worker.clone(),
                    hotsheet_model::ClaimEventKind::Release
                )
            ]
        );
        // A worker's claim succeeds while the terminal is open, and the rule's turn goes on.
        claim_for(
            &harness,
            &ticket,
            "synthetic-worker",
            Duration::from_secs(1800),
        );
        release_for(&harness, &ticket, "synthetic-worker");
        // The session claims the ticket for its actual work.
        claim_for(
            &harness,
            &ticket,
            &session_worker,
            Duration::from_secs(1800),
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            !session.is_finished(),
            "the turn lasts while the terminal is open"
        );
        close_rule_terminal(&harness, session, &id).await;
        // The exit is announced only after the session's claims were released (HS2-1VAW1C).
        assert_eq!(
            harness
                .entry
                .store
                .read_ticket(&ticket.id)
                .unwrap()
                .claimed_by,
            None
        );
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
        for terminal in [false, true] {
            let prompt = session_prompt("  Do the thing.  ", &rule, "HS-1", "c:01X", terminal);
            assert!(prompt.starts_with("Do the thing.\n\nAutomation rule \"UX 'intake'\" matched"));
            assert!(prompt.contains("HS-1 (qualified id c:01X)"));
            assert!(
                session_prompt("", &rule, "HS-1", "c:01X", terminal)
                    .starts_with("$hotsheet Automation rule")
            );
        }
    }

    /// HS2-QZVKDV: a rule's session is told that a preparing change leaves the ticket's status,
    /// and how a delivery claims: a rule's fence keeps the ticket's status, Backlog included
    /// (HS2-GC7T9C), and everything else starts it.
    #[test]
    fn hs2_qzvkdv_rule_sessions_claim_without_starting() {
        use crate::routes::command_schedules::rule_claim_start;
        use hotsheet_ticketing::ops::ClaimStart;
        let rule: AutomationRule = serde_json::from_value(serde_json::json!(
            {"id": "m", "name": "Determine milestone",
             "action": {"kind": "session", "command_id": "milestone"}}
        ))
        .unwrap();
        for terminal in [false, true] {
            let prompt = session_prompt("Pick a milestone.", &rule, "HS-1", "c:01X", terminal);
            assert!(prompt.contains("leaves its status as it is"), "{prompt}");
        }
        assert_eq!(rule_claim_start(true), ClaimStart::Keep);
        assert_eq!(rule_claim_start(false), ClaimStart::Start);
    }

    /// HS2-0AK8SE: a background rule session is told that Hot Sheet holds no claim for it, so a
    /// preparing edit such as a milestone needs none and real work claims first; it is never told
    /// that the ticket is already claimed.
    #[test]
    fn hs2_0ak8se_background_rule_sessions_are_told_they_hold_no_claim() {
        let rule: AutomationRule = serde_json::from_value(serde_json::json!(
            {"id": "m", "name": "Determine milestone",
             "action": {"kind": "instructions", "instructions": "Pick a milestone."}}
        ))
        .unwrap();
        let prompt = session_prompt("Pick a milestone.", &rule, "HS-1", "c:01X", false);
        assert!(
            prompt.contains("Hot Sheet holds no claim on the ticket for this AI session"),
            "{prompt}"
        );
        assert!(prompt.contains("needs no claim"), "{prompt}");
        assert!(
            prompt.contains("Before beginning the ticket's actual work, claim it"),
            "{prompt}"
        );
        assert!(!prompt.contains("already claimed"), "{prompt}");
        assert!(prompt.ends_with("when this turn ends."), "{prompt}");
    }

    /// HS2-8Y3M16: a terminal rule session is told the same: Hot Sheet holds no claim for it, a
    /// preparing edit needs none, and real work claims first. Its claim is released when its
    /// terminal closes; it is never told that the ticket is already claimed.
    #[test]
    fn hs2_8y3m16_terminal_rule_sessions_are_told_they_hold_no_claim() {
        let rule: AutomationRule = serde_json::from_value(serde_json::json!(
            {"id": "m", "name": "Determine milestone",
             "action": {"kind": "instructions", "instructions": "Pick a milestone.", "mode": "terminal"}}
        ))
        .unwrap();
        let prompt = session_prompt("Pick a milestone.", &rule, "HS-1", "c:01X", true);
        assert!(
            prompt.contains("Hot Sheet holds no claim on the ticket for this AI session"),
            "{prompt}"
        );
        assert!(prompt.contains("needs no claim"), "{prompt}");
        assert!(
            prompt.contains("Before beginning the ticket's actual work, claim it"),
            "{prompt}"
        );
        assert!(
            prompt.ends_with("releases this session's claim when this terminal closes."),
            "{prompt}"
        );
        assert!(!prompt.contains("already claimed"), "{prompt}");
        assert!(!prompt.contains("without starting it"), "{prompt}");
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
