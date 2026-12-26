//! Group new tickets automatically (HS2-FN018Q, `docs/35-ticket-groups.md` §35.6).
//!
//! When a project's shared `auto_group_new_tickets` setting is on (the default), every new
//! ungrouped ticket in one of its Git stores is offered to the project's ordered AI tools in a
//! private one-shot turn, however it was created: in this server, by the CLI or MCP, in another
//! window, or by a clone whose write the watcher reports. New tickets are coalesced per store for
//! [`COALESCE`] and described together (at most [`AUTO_GROUP_BATCH_LIMIT`] per turn), so an agent
//! fan-out spends one turn rather than one per ticket. The reply follows the app's Add to Group ›
//! Automatic rules (`hotsheet_ticketing::groups::auto`); each choice is written only if the ticket
//! is still ungrouped, as an ordinary group change. Failures (no drivable tool, a failed or
//! timed-out turn, an unusable reply) write nothing for their batch, which is logged as skipped;
//! later batches still get turns until [`MAX_CONSECUTIVE_FAILED_TURNS`] fail in a row
//! (HS2-V50Q59). A ticket is considered at most once per run.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use hotsheet_model::{Status, Ulid};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::groups::GroupRegistry;
use hotsheet_ticketing::groups::auto::{
    AUTO_GROUP_BATCH_LIMIT, AutoGroupChoice, AutoGroupTicket, auto_group_prompt,
    parse_auto_group_reply,
};
use hotsheet_ticketing::{Settings, ops};
use tokio::sync::broadcast::error::RecvError;

use crate::AppState;

/// How long a store's new tickets are gathered before one turn describes them all.
pub const COALESCE: Duration = Duration::from_secs(3);
/// A ticket counts as new only when it was created within this window; an older ticket
/// that is merely edited, or one a server restart finds again, is never grouped.
pub const NEW_TICKET_WINDOW: Duration = Duration::from_secs(10 * 60);
/// The longest an automatic-grouping turn may run before it is interrupted.
pub const TURN_LIMIT: Duration = Duration::from_secs(3 * 60);
/// The system actor recorded on automatic group changes.
pub const AUTO_GROUP_ACTOR: &str = "hotsheet-auto-group";
/// HS2-V50Q59: after this many turns in a row fail for one burst, its remaining batches are
/// skipped without a turn. Each failed turn may take the whole [`TURN_LIMIT`] across every
/// configured tool, so a burst never holds the worker longer than this many limits.
pub const MAX_CONSECUTIVE_FAILED_TURNS: usize = 2;

/// HS2-V50Q59: one batch of a burst that got no usable turn, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkippedBatch {
    pub index: usize,
    pub reason: String,
}

/// HS2-V50Q59 (docs/35 §35.8): run `turn` for each batch in order. A failed turn skips only its
/// own batch, as an unusable reply already did, and the next batch still gets its turn. After
/// [`MAX_CONSECUTIVE_FAILED_TURNS`] failures in a row, the rest are skipped without a turn,
/// so a burst stays bounded when every tool is down. A successful turn resets the count.
/// Returns the skipped batches in order.
pub(crate) fn turn_each_batch<B>(
    batches: &[B],
    mut turn: impl FnMut(&B) -> Result<(), String>,
) -> Vec<SkippedBatch> {
    let mut skipped = Vec::new();
    let mut failed_in_a_row = 0;
    for (index, batch) in batches.iter().enumerate() {
        if failed_in_a_row >= MAX_CONSECUTIVE_FAILED_TURNS {
            skipped.push(SkippedBatch {
                index,
                reason: format!("not asked after {failed_in_a_row} failed turns in a row"),
            });
            continue;
        }
        match turn(batch) {
            Ok(()) => failed_in_a_row = 0,
            Err(reason) => {
                failed_in_a_row += 1;
                skipped.push(SkippedBatch { index, reason });
            }
        }
    }
    skipped
}

/// One turn's request: the project, its store, its settings, and the prompt.
pub struct AskRequest<'a> {
    pub project_root: &'a Path,
    pub store_root: &'a Path,
    pub settings: &'a Settings,
    pub prompt: &'a str,
    pub tickets: &'a [AutoGroupTicket],
    pub groups: &'a BTreeMap<String, String>,
}

/// Runs one private turn and returns the assistant's text; injectable for tests.
pub type Ask = Arc<dyn Fn(&AskRequest<'_>) -> Result<String, String> + Send + Sync>;

/// Start the subscriber with the project's default AI tool. The handle keeps the bus task.
pub fn spawn_auto_grouper(state: AppState) -> tokio::task::JoinHandle<()> {
    let asking = state.clone();
    spawn_auto_grouper_with(
        state,
        Arc::new(move |request: &AskRequest<'_>| ask_default_tool(&asking, request)),
    )
}

/// Start the subscriber with a given `ask` (tests pass a scripted reply).
pub fn spawn_auto_grouper_with(state: AppState, ask: Ask) -> tokio::task::JoinHandle<()> {
    let mut events = state.subscribe();
    let (queued, pending) = mpsc::channel::<(String, String)>();
    let worker = state.clone();
    std::thread::Builder::new()
        .name("hotsheet-auto-group".into())
        .spawn(move || work(&worker, &pending, &ask))
        .expect("spawn the automatic grouping worker");
    tokio::spawn(async move {
        loop {
            // HS2-SDDD2A: end with the server; dropping the channel ends the worker too.
            let event = tokio::select! {
                event = events.recv() => event,
                () = state.stopping() => break,
            };
            match event {
                Ok(event) => {
                    if (event.kind == "created" || event.kind == "changed")
                        && !event.id.is_empty()
                        && queued.send((event.store, event.id)).is_err()
                    {
                        break;
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "automatic grouping fell behind the change bus");
                }
                Err(RecvError::Closed) => break,
            }
        }
    })
}

/// Gather new tickets per store and group each store's batch once it has been quiet for
/// [`COALESCE`]. Blocks on the channel while nothing is pending, so an idle server does no work.
fn work(state: &AppState, pending: &mpsc::Receiver<(String, String)>, ask: &Ask) {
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
            if state.is_stopping() {
                return;
            }
            let Some((_, ids)) = batches.remove(&store) else {
                continue;
            };
            // HS2-SDDD2A: an AI turn and its group writes are server-owned work, so a safe
            // restart waits for them. While a restart or compaction check holds admission
            // closed the batch keeps its tickets and is tried again after the quiet window.
            let Some(_work) = state.begin_background_work() else {
                batches.insert(store, (Instant::now() + COALESCE, ids));
                continue;
            };
            group_batch(state, &store, &ids, ask);
        }
    }
}

/// The project that owns a store: its code checkout root and settings.
pub(crate) fn project_for(state: &AppState, store_root: &Path) -> Option<(PathBuf, Settings)> {
    let checkouts = state.checkout_registry.list().ok()?;
    checkouts
        .into_iter()
        .find(|checkout| {
            checkout
                .stores
                .iter()
                .any(|root| crate::watcher::same_path(Path::new(root), store_root))
        })
        .map(|checkout| (PathBuf::from(&checkout.root), checkout.settings()))
}

/// Whether a ticket is a new, ungrouped, live ticket.
fn eligible(ticket: &hotsheet_model::Ticket, now: time::OffsetDateTime) -> bool {
    if ticket.group.is_some() || matches!(ticket.status, Status::Deleted | Status::Moved) {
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

/// Whether the machine-wide Automatic ticket grouping feature is on (HS2-3GJZGG). A settings file
/// that cannot be read leaves it at its default, off.
fn auto_grouping_feature_on(state: &AppState, store_root: &std::path::Path) -> bool {
    use hotsheet_ticketing::features::{AUTO_GROUPING, is_on, setting_key};
    let settings = hotsheet_ticketing::Settings::with_global_home(store_root, state.machine_home());
    let stored = settings
        .get(
            &setting_key(AUTO_GROUPING),
            hotsheet_ticketing::Scope::Global,
        )
        .ok()
        .flatten();
    is_on(AUTO_GROUPING, stored.as_ref())
}

/// Ask once for a store's batch and apply every usable choice.
fn group_batch(state: &AppState, store_id: &str, ids: &[Ulid], ask: &Ask) {
    let Some(entry) = state.host.get(store_id) else {
        return;
    };
    let store_root = entry.store.root().to_path_buf();
    // The machine-wide Automatic ticket grouping feature (HS2-3GJZGG) gates the AI turn; the
    // project setting keeps its value while the feature is off.
    if !auto_grouping_feature_on(state, &store_root) {
        return;
    }
    let Some((project_root, settings)) = project_for(state, &store_root) else {
        return;
    };
    match settings.auto_group_new_tickets() {
        Ok(true) => {}
        Ok(false) => return,
        Err(error) => {
            tracing::warn!(%error, "automatic grouping setting is invalid; skipping");
            return;
        }
    }
    let now = time::OffsetDateTime::now_utc();
    let tickets: Vec<hotsheet_model::Ticket> = ids
        .iter()
        .filter_map(|id| entry.store.read_ticket(id).ok())
        .filter(|ticket| eligible(ticket, now))
        .collect();
    if tickets.is_empty() {
        return;
    }
    let registry = GroupRegistry::for_checkout(&project_root);
    let chunks: Vec<&[hotsheet_model::Ticket]> = tickets.chunks(AUTO_GROUP_BATCH_LIMIT).collect();
    let skipped = turn_each_batch(&chunks, |chunk| {
        let groups = registry
            .names()
            .map_err(|error| format!("the group registry could not be read: {error}"))?;
        let batch: Vec<AutoGroupTicket> = chunk
            .iter()
            .map(|ticket| AutoGroupTicket {
                slug: ticket.slug.clone(),
                title: ticket.title.clone(),
                category: ticket.category.clone(),
            })
            .collect();
        let prompt = auto_group_prompt(&batch, &groups);
        let reply = ask(&AskRequest {
            project_root: &project_root,
            store_root: &store_root,
            settings: &settings,
            prompt: &prompt,
            tickets: &batch,
            groups: &groups,
        })?;
        // A completed turn whose reply is unusable writes nothing for its batch but is not a
        // failed turn: the tools answered.
        match parse_auto_group_reply(&reply, &batch, &groups) {
            Ok(choices) => {
                for choice in choices {
                    apply(state, &entry, &registry, chunk, &choice);
                }
            }
            Err(error) => {
                tracing::info!(%error, tickets = batch.len(), "automatic grouping reply was unusable");
            }
        }
        Ok(())
    });
    // HS2-V50Q59 (docs/35 §35.8): every skipped candidate is logged, by slug, with its batch's
    // reason. A ticket is still considered at most once per server run.
    for SkippedBatch { index, reason } in skipped {
        let slugs: Vec<&str> = chunks[index]
            .iter()
            .map(|ticket| ticket.slug.as_str())
            .collect();
        tracing::info!(
            %reason,
            batch = index + 1,
            batches = chunks.len(),
            tickets = slugs.len(),
            slugs = %slugs.join(","),
            "automatic grouping skipped a batch"
        );
    }
}

/// Write one choice if its ticket is still ungrouped.
fn apply(
    state: &AppState,
    entry: &crate::multistore::StoreEntry,
    registry: &GroupRegistry,
    tickets: &[hotsheet_model::Ticket],
    choice: &AutoGroupChoice,
) {
    let Some(ticket) = tickets.iter().find(|ticket| ticket.slug == choice.slug()) else {
        return;
    };
    // A person (or another writer) may have grouped it while the AI was thinking.
    match entry.store.read_ticket(&ticket.id) {
        Ok(current) if current.group.is_none() => {}
        _ => return,
    }
    let id = match choice {
        AutoGroupChoice::Existing { id, .. } => id.clone(),
        AutoGroupChoice::New { name, .. } => match registry.find_or_create(name) {
            Ok((id, _, _)) => id,
            Err(error) => {
                tracing::warn!(%error, "automatic grouping could not create a group");
                return;
            }
        },
    };
    let patch = ops::TicketPatch {
        group: Some(Some(id)),
        actor: Some(hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::System,
            id: Some(AUTO_GROUP_ACTOR.into()),
            on_behalf_of: None,
        }),
        ..ops::TicketPatch::default()
    };
    match ops::update(&entry.store, &ticket.id, crate::now(), patch) {
        Ok(updated) => state.changed_in(entry, "updated", &updated),
        Err(error) => tracing::warn!(%error, "automatic grouping could not write a group"),
    }
}

/// Try configured tools in order within one overall turn budget (HS2-RWA8V6).
fn ask_default_tool(state: &AppState, request: &AskRequest<'_>) -> Result<String, String> {
    let order = hotsheet_ticketing::sync_ai::configured_ai_tools(request.settings);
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
        let reply = ask_tool(state, request, tool, remaining)?;
        validate_reply(reply, request.tickets, request.groups)
    })
}

/// A completed but unusable turn must leave room for the next configured tool.
fn validate_reply(
    reply: String,
    tickets: &[AutoGroupTicket],
    groups: &BTreeMap<String, String>,
) -> Result<String, String> {
    parse_auto_group_reply(&reply, tickets, groups)
        .map_err(|error| format!("unusable automatic-grouping reply: {error}"))?;
    Ok(reply)
}

/// One successful reply ends the search; a failed primary never consumes the batch.
pub(crate) fn try_ordered_tools(
    order: &[String],
    available: &[String],
    mut attempt: impl FnMut(&str) -> Result<String, String>,
) -> Result<String, String> {
    let mut failures = Vec::new();
    for tool in order {
        if !available.contains(tool) {
            failures.push(format!("{tool}: unavailable"));
            continue;
        }
        match attempt(tool) {
            Ok(reply) => {
                if failures.is_empty() {
                    tracing::debug!(%tool, "automatic grouping used the primary AI tool");
                } else {
                    tracing::info!(%tool, skipped = ?failures, "automatic grouping used a backup AI tool");
                }
                return Ok(reply);
            }
            Err(error) if error == "turn budget exhausted" => {
                failures.push(format!("{tool}: turn budget exhausted"));
                break;
            }
            Err(_) => failures.push(format!("{tool}: turn failed")),
        }
    }
    Err(format!(
        "all configured AI tools failed: {}",
        failures.join(", ")
    ))
}

/// Run one private turn of one installed AI tool.
fn ask_tool(
    state: &AppState,
    request: &AskRequest<'_>,
    tool: &str,
    remaining: Duration,
) -> Result<String, String> {
    run_private_turn(
        state,
        &PrivateTurn {
            project_root: request.project_root,
            store_root: request.store_root,
            prompt: request.prompt,
            label: "hotsheet-auto-group",
        },
        tool,
        remaining,
    )
}

/// One private, never-displayed AI turn: automatic grouping and automation rules (HS2-RTPZFT).
pub(crate) struct PrivateTurn<'a> {
    pub project_root: &'a Path,
    pub store_root: &'a Path,
    pub prompt: &'a str,
    /// Prefix of the turn's connection id, naming the feature that asked.
    pub label: &'a str,
}

/// Run one private turn of one installed AI tool within `remaining`.
pub(crate) fn run_private_turn(
    state: &AppState,
    request: &PrivateTurn<'_>,
    tool: &str,
    remaining: Duration,
) -> Result<String, String> {
    let mut envs = vec![format!(
        "HOTSHEET_PROJECT={}",
        request.project_root.display()
    )];
    if let Some(url) = state.terminal_server_url.lock_or_recover().clone() {
        envs.push(format!("HOTSHEET_SERVER={url}"));
        envs.push(format!("HOTSHEET_SECRET={}", state.secret.expose()));
    }
    // HS2-45SNE9: the Claude-channel and app-server transports, for native turns.
    hotsheet_ai_drive::install();
    let trigger = hotsheet_aitools::prepare_trigger_with_home(
        request.store_root,
        tool,
        hotsheet_aitools::TriggerOptions {
            project: Some(request.project_root.to_path_buf()),
            envs,
            journal_home: Some(state.machine_home().to_path_buf()),
            plugin_dirs: Some(state.plugin_dirs.to_vec()),
            ai_drive: state.ai_drive_route(),
            ..hotsheet_aitools::TriggerOptions::default()
        },
    )
    .map_err(|error| error.to_string())?
    // The prompt asks for no tools; any approval still waits for a person, never auto-approves.
    .with_permission_bridge(state.permission_bridge());
    let control = hotsheet_aitools::TurnControl::default();
    let (finished, timer_done) = mpsc::channel::<()>();
    let timeout = control.clone();
    std::thread::spawn(move || {
        if timer_done.recv_timeout(remaining) == Err(RecvTimeoutError::Timeout) {
            timeout.request_interrupt();
        }
    });
    let mut output = String::new();
    let mut turns = hotsheet_aitools::ConnectionRegistry::new(30_000);
    let result = trigger.run_turn_controlled_with_options(
        hotsheet_aitools::TurnRequest {
            prompt: request.prompt,
            resume: None,
            session_cost_baseline_usd: None,
            model: None,
            effort: None,
            permission_mode: None,
            worker: true,
            conn_id: format!("{}-{}", request.label, Ulid::new()),
        },
        &mut turns,
        &control,
        &mut |event| {
            if let hotsheet_aitools::TurnEvent::Output(text) = event {
                output.push_str(text);
            }
        },
    );
    let _ = finished.send(()); // the receiver may be gone; nothing to tell
    if control.interrupt_requested() {
        return Err("the AI did not answer in time".into());
    }
    result
        .map_err(|error| error.to_string())?
        .reason
        .session_result()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_rwa8v6_failed_primary_uses_backup_once_in_order() {
        let order = vec!["claude".into(), "codex".into(), "opencode".into()];
        let mut attempted = Vec::new();
        let reply = try_ordered_tools(&order, &order, |tool| {
            attempted.push(tool.to_owned());
            if tool == "claude" {
                Err("subscription exhausted".into())
            } else {
                Ok("reply".into())
            }
        });
        assert_eq!(reply.as_deref(), Ok("reply"));
        assert_eq!(attempted, ["claude", "codex"]);
    }

    #[test]
    fn hs2_rwa8v6_unavailable_primary_and_all_fail_report_candidates() {
        let order = vec!["claude".into(), "codex".into()];
        let mut attempted = Vec::new();
        let error = try_ordered_tools(&order, &["codex".into()], |tool| {
            attempted.push(tool.to_owned());
            Err("failed".into())
        })
        .unwrap_err();
        assert_eq!(attempted, ["codex"]);
        assert!(error.contains("claude: unavailable"));
        assert!(error.contains("codex: turn failed"));
    }

    #[test]
    fn hs2_rwa8v6_empty_or_malformed_reply_advances_to_backup() {
        let order = vec!["claude".into(), "codex".into(), "opencode".into()];
        let tickets = vec![AutoGroupTicket {
            slug: "HS2-1".into(),
            title: "Synthetic ticket".into(),
            category: "task".into(),
        }];
        let groups = BTreeMap::new();
        let mut attempted = Vec::new();
        let reply = try_ordered_tools(&order, &order, |tool| {
            attempted.push(tool.to_owned());
            let text = match tool {
                "claude" => "",
                "codex" => "not JSON",
                _ => r#"{"assignments":[]}"#,
            };
            validate_reply(text.into(), &tickets, &groups)
        });
        assert_eq!(reply.as_deref(), Ok(r#"{"assignments":[]}"#));
        assert_eq!(attempted, order);
    }

    fn ticket(minutes_old: i64, group: Option<&str>, status: Status) -> hotsheet_model::Ticket {
        hotsheet_model::Ticket {
            created_at: hotsheet_model::Timestamp::from_datetime(
                time::OffsetDateTime::now_utc() - time::Duration::minutes(minutes_old),
            ),
            group: group.map(str::to_owned),
            status,
            ..hotsheet_model::Ticket::default()
        }
    }

    use std::sync::Mutex;

    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata};

    struct Harness {
        _dir: tempfile::TempDir,
        state: AppState,
        entry: crate::multistore::StoreEntry,
        code: PathBuf,
        prompts: Arc<Mutex<Vec<String>>>,
        bus: tokio::task::JoinHandle<()>,
    }

    /// A served Git store linked to a registered checkout, with the grouper running on a
    /// scripted `ask` that answers `reply(prompt)` and records every prompt.
    fn harness(reply: impl Fn(&str) -> String + Send + Sync + 'static) -> Harness {
        harness_with(move |prompt| Ok(reply(prompt)))
    }

    /// [`harness`] with a turn that may fail (HS2-V50Q59).
    fn harness_with(
        reply: impl Fn(&str) -> Result<String, String> + Send + Sync + 'static,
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
        let state = AppState::new(store, "secret".into())
            .unwrap()
            .with_machine_home(dir.path().join("home"))
            .with_checkout_registry(&registry);
        // The Automatic ticket grouping feature is experimental (off by default, HS2-3GJZGG).
        set_feature(&state, true);
        state.host.register(state.default_entry());
        let entry = state.default_entry();
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let seen = prompts.clone();
        let bus = spawn_auto_grouper_with(
            state.clone(),
            Arc::new(move |request: &AskRequest<'_>| {
                seen.lock().unwrap().push(request.prompt.to_owned());
                reply(request.prompt)
            }),
        );
        Harness {
            _dir: dir,
            state,
            entry,
            code,
            prompts,
            bus,
        }
    }

    fn set_feature(state: &AppState, on: bool) {
        Settings::with_global_home(state.store.root(), state.machine_home())
            .set(
                "features.auto-grouping",
                serde_json::json!(on),
                hotsheet_ticketing::Scope::Global,
            )
            .unwrap();
    }

    fn create(harness: &Harness, title: &str, group: Option<&str>) -> hotsheet_model::Ticket {
        ops::create(
            &harness.entry.store,
            Ulid::new(),
            "HS",
            crate::now(),
            NewTicket {
                title: title.into(),
                group: group.map(str::to_owned),
                ..NewTicket::default()
            },
        )
        .unwrap()
    }

    async fn group_of(harness: &Harness, ticket: &hotsheet_model::Ticket) -> Option<String> {
        for _ in 0..200 {
            let current = harness.entry.store.read_ticket(&ticket.id).unwrap();
            if current.group.is_some() {
                return current.group;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        None
    }

    /// HS2-FN018Q: a server-created ticket and an externally written one (reported as
    /// `changed`) are grouped in one coalesced turn; a new name creates the group, an existing
    /// group is reused, and an already grouped ticket is never offered.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_fn018q_new_tickets_are_grouped_in_one_coalesced_turn() {
        let harness = harness(|prompt| {
            let context: serde_json::Value =
                serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
            let slugs: Vec<String> = context["tickets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|ticket| ticket["slug"].as_str().unwrap().to_owned())
                .collect();
            let existing = context["groups"][0]["id"].as_str().unwrap().to_owned();
            serde_json::json!({"assignments": [
                {"slug": slugs[0], "new_group": "Release notes"},
                {"slug": slugs[1], "group_id": existing},
            ]})
            .to_string()
        });
        let (billing, _, _) = GroupRegistry::for_checkout(&harness.code)
            .find_or_create("Billing")
            .unwrap();
        let grouped = create(&harness, "Already grouped", Some(&billing));
        let server = create(&harness, "Written through the server", None);
        let external = create(&harness, "Written by the CLI", None);
        harness
            .state
            .changed_in(&harness.entry, "created", &grouped);
        harness.state.changed_in(&harness.entry, "created", &server);
        harness
            .state
            .changed_in(&harness.entry, "changed", &external);

        let first = group_of(&harness, &server)
            .await
            .expect("server ticket grouped");
        let second = group_of(&harness, &external)
            .await
            .expect("external ticket grouped");
        let names = GroupRegistry::for_checkout(&harness.code).names().unwrap();
        assert_eq!(names[&first], "Release notes");
        assert_eq!(second, billing);
        let prompts = harness.prompts.lock().unwrap().clone();
        assert_eq!(prompts.len(), 1, "one coalesced turn: {prompts:?}");
        assert!(!prompts[0].contains("Already grouped"));
        // Edits to the grouped tickets do not ask again.
        harness.state.changed_in(&harness.entry, "updated", &server);
        harness
            .state
            .changed_in(&harness.entry, "changed", &external);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert_eq!(harness.prompts.lock().unwrap().len(), 1);
    }

    /// HS2-V50Q59: a failed turn skips only its own batch; the later batches still get theirs.
    #[test]
    fn hs2_v50q59_a_failed_first_turn_still_turns_every_later_batch() {
        let mut asked = Vec::new();
        let skipped = turn_each_batch(&["a", "b", "c"], |batch| {
            asked.push(*batch);
            if *batch == "a" {
                Err("the turn timed out".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(asked, ["a", "b", "c"]);
        assert_eq!(
            skipped,
            [SkippedBatch {
                index: 0,
                reason: "the turn timed out".into()
            }]
        );
        // A success between failures resets the count, so alternating failures never stop it.
        let mut asked = 0;
        let skipped = turn_each_batch(&[1, 2, 3, 4, 5], |batch| {
            asked += 1;
            if batch % 2 == 1 {
                Err("failed".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(asked, 5);
        assert_eq!(
            skipped.iter().map(|batch| batch.index).collect::<Vec<_>>(),
            [0, 2, 4]
        );
    }

    /// HS2-V50Q59: when every turn fails, the burst stops asking after
    /// MAX_CONSECUTIVE_FAILED_TURNS and still reports every batch as skipped.
    #[test]
    fn hs2_v50q59_every_turn_failing_is_bounded_and_skips_every_batch() {
        let mut asked = 0;
        let skipped = turn_each_batch(&[(); 5], |()| {
            asked += 1;
            Err("no tool answered".into())
        });
        assert_eq!(asked, MAX_CONSECUTIVE_FAILED_TURNS);
        assert_eq!(
            skipped.iter().map(|batch| batch.index).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4]
        );
        assert_eq!(skipped[0].reason, "no tool answered");
        assert_eq!(
            skipped[4].reason,
            format!("not asked after {MAX_CONSECUTIVE_FAILED_TURNS} failed turns in a row")
        );
        assert!(turn_each_batch(&[] as &[(); 0], |()| Ok(())).is_empty());
    }

    /// HS2-V50Q59: through the real grouper, a burst bigger than one batch whose first turn
    /// fails still groups the tickets of the next batch.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_v50q59_a_failed_first_batch_still_groups_the_next_one() {
        let turns = Arc::new(Mutex::new(0usize));
        let counted = turns.clone();
        let harness = harness_with(move |prompt| {
            let mut turns = counted.lock().unwrap();
            *turns += 1;
            if *turns == 1 {
                return Err("synthetic tool failure".into());
            }
            let context: serde_json::Value =
                serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
            let assignments: Vec<serde_json::Value> = context["tickets"]
                .as_array()
                .unwrap()
                .iter()
                .map(
                    |ticket| serde_json::json!({"slug": ticket["slug"], "new_group": "Follow-ups"}),
                )
                .collect();
            Ok(serde_json::json!({ "assignments": assignments }).to_string())
        });
        let tickets: Vec<hotsheet_model::Ticket> = (0..=AUTO_GROUP_BATCH_LIMIT)
            .map(|index| create(&harness, &format!("Synthetic burst ticket {index}"), None))
            .collect();
        for ticket in &tickets {
            harness.state.changed_in(&harness.entry, "created", ticket);
        }
        let last = tickets.last().unwrap();
        assert!(
            group_of(&harness, last).await.is_some(),
            "the second batch was grouped after the first turn failed"
        );
        assert_eq!(*turns.lock().unwrap(), 2);
        let prompts = harness.prompts.lock().unwrap().clone();
        assert_eq!(prompts.len(), 2);
        // The failed first batch wrote nothing; only the second batch's ticket is grouped.
        let ungrouped = tickets
            .iter()
            .filter(|ticket| {
                harness
                    .entry
                    .store
                    .read_ticket(&ticket.id)
                    .unwrap()
                    .group
                    .is_none()
            })
            .count();
        assert_eq!(ungrouped, AUTO_GROUP_BATCH_LIMIT);
    }

    /// HS2-FN018Q: with the project's setting off no turn runs; an unusable reply writes nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_fn018q_setting_off_or_unusable_reply_writes_nothing() {
        let harness = harness(|_| "I would rather not.".into());
        Settings::for_project(&harness.code)
            .set(
                hotsheet_ticketing::AUTO_GROUP_NEW_TICKETS_SETTING,
                serde_json::json!(false),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
        let off = create(&harness, "Setting off", None);
        harness.state.changed_in(&harness.entry, "created", &off);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert!(harness.prompts.lock().unwrap().is_empty());

        Settings::for_project(&harness.code)
            .set(
                hotsheet_ticketing::AUTO_GROUP_NEW_TICKETS_SETTING,
                serde_json::json!(true),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
        let on = create(&harness, "Setting on", None);
        harness.state.changed_in(&harness.entry, "created", &on);
        for _ in 0..200 {
            if !harness.prompts.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(harness.prompts.lock().unwrap().len(), 1);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            harness
                .entry
                .store
                .read_ticket(&on.id)
                .unwrap()
                .group
                .is_none()
        );
    }

    /// HS2-3GJZGG: with the machine-wide Automatic ticket grouping feature off no turn runs,
    /// even though the project setting stays on; turning the feature back on resumes grouping.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_3gjzgg_feature_off_spends_no_turn_and_keeps_the_project_setting() {
        let harness = harness(|_| "I would rather not.".into());
        set_feature(&harness.state, false);
        let off = create(&harness, "Feature off", None);
        harness.state.changed_in(&harness.entry, "created", &off);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert!(harness.prompts.lock().unwrap().is_empty());
        assert!(
            Settings::for_project(&harness.code)
                .auto_group_new_tickets()
                .unwrap(),
            "the project setting keeps its value"
        );

        set_feature(&harness.state, true);
        let on = create(&harness, "Feature on", None);
        harness.state.changed_in(&harness.entry, "created", &on);
        for _ in 0..200 {
            if !harness.prompts.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(harness.prompts.lock().unwrap().len(), 1);
    }

    #[test]
    fn hs2_fn018q_only_new_ungrouped_live_tickets_are_eligible() {
        let now = time::OffsetDateTime::now_utc();
        assert!(eligible(&ticket(0, None, Status::NotStarted), now));
        assert!(eligible(&ticket(9, None, Status::Backlog), now));
        assert!(!eligible(&ticket(11, None, Status::NotStarted), now));
        assert!(!eligible(&ticket(0, Some("g1"), Status::NotStarted), now));
        assert!(!eligible(&ticket(0, None, Status::Deleted), now));
        assert!(!eligible(&ticket(0, None, Status::Moved), now));
    }

    /// HS2-SDDD2A: the grouper's bus task ends when the server stops, and a ticket created
    /// afterwards is never offered to the AI tool.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_sddd2a_the_grouper_ends_when_the_server_stops() {
        let mut harness = harness(|_| "{}".into());
        harness.state.begin_stopping();
        tokio::time::timeout(Duration::from_secs(10), &mut harness.bus)
            .await
            .expect("the bus task ends when the server stops")
            .unwrap();
        let late = create(&harness, "Created while stopping", None);
        harness.state.changed_in(&harness.entry, "created", &late);
        tokio::time::sleep(COALESCE + Duration::from_millis(500)).await;
        assert!(harness.prompts.lock().unwrap().is_empty());
    }

    /// Wait on a blocking receiver without stalling the runtime.
    async fn received(
        receiver: std::sync::mpsc::Receiver<()>,
        within: Duration,
    ) -> std::sync::mpsc::Receiver<()> {
        tokio::task::spawn_blocking(move || {
            receiver
                .recv_timeout(within)
                .expect("a grouping turn started");
            receiver
        })
        .await
        .unwrap()
    }

    /// HS2-SDDD2A: a grouping turn counts as background work, so a safe restart refuses
    /// while it runs. While admission is closed a new batch waits, then runs once it reopens.
    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_sddd2a_grouping_counts_for_quiescence_and_waits_for_admission() {
        let (entered_tx, entered) = std::sync::mpsc::channel::<()>();
        let (finish, finish_rx) = std::sync::mpsc::channel::<()>();
        let entered_tx = Mutex::new(entered_tx);
        let finish_rx = Mutex::new(finish_rx);
        let harness = harness(move |_| {
            entered_tx.lock().unwrap().send(()).unwrap();
            finish_rx.lock().unwrap().recv().unwrap();
            "not a grouping reply".into()
        });
        let held = create(&harness, "Held turn", None);
        harness.state.changed_in(&harness.entry, "created", &held);
        let entered = received(entered, Duration::from_secs(20)).await;
        let report = harness.state.quiescence_report();
        assert!(
            report
                .blockers
                .iter()
                .any(|blocker| blocker.kind == "background_tasks" && blocker.count == 1),
            "{report:?}"
        );

        // A restart check closes admission while the turn runs; the turn then ends.
        harness
            .state
            .lifecycle
            .quiescing
            .store(true, std::sync::atomic::Ordering::Release);
        finish.send(()).unwrap();
        let waiting = create(&harness, "Waits for admission", None);
        harness
            .state
            .changed_in(&harness.entry, "created", &waiting);
        tokio::time::sleep(COALESCE * 2 + Duration::from_millis(500)).await;
        assert_eq!(
            harness.prompts.lock().unwrap().len(),
            1,
            "no turn while admission is closed"
        );
        assert!(harness.state.quiescence_report().quiescent);

        // Reopening admission runs the waiting batch once.
        finish.send(()).unwrap();
        harness.state.lifecycle.reopen_admission();
        received(entered, COALESCE * 3).await;
        let prompts = harness.prompts.lock().unwrap().clone();
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        assert!(prompts[1].contains("Waits for admission"));
    }
}
