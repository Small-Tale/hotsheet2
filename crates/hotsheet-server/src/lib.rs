//! Hot Sheet 2 server: a thin HTTP + WebSocket layer over the shared engine
//! (`hotsheet-ticketing::ops`), the single authority every GUI talks to
//! (`docs/04-core-server-cli.md` §4.3). v1 is loopback + shared-secret (Tier 0).
//! Reads go through the SQLite/FTS index (HS2-5); a filesystem watcher (HS2-6) keeps
//! it fresh and broadcasts change events, so a CLI/git edit shows up live. Terminals
//! (HS2-10) and the detached lifecycle (HS2-59) are separate.

mod activity_capture;
mod ai_tool_discovery;
pub mod announcer_milestones;
mod api_error;
pub mod auto_group;
pub mod automation;
pub mod automation_offered;
mod blocking_offload;
pub mod bundled_ticket_sources;
mod catch_panic;
mod change_contract;
pub mod ci_follow;
pub mod ci_status;
pub mod claim_conflict_push;
pub mod claim_notice_ledger;
pub mod client_drive;
mod code_plugins;
mod code_ref_watch;
mod codex_reply_attempts;
/// HS2-9GGNQQ: the FSEvents round-trip pre-flight of the real-stream watcher tests.
#[cfg(test)]
#[path = "../../test-support/fsevents_preflight.rs"]
mod fsevents_preflight;

/// HS2-9GGNQQ: fail the calling real-stream test at once with an `fseventsd saturated:`
/// message when one round trip through a raw `notify` FSEvents stream (not Hot Sheet's own
/// watcher, so a regression of ours is never blamed on the host) is over its cap. Returns
/// at once off macOS.
#[cfg(test)]
pub(crate) fn require_fsevents_round_trip() {
    fsevents_preflight::require_healthy(|dir, events| {
        hotsheet_jobs::watch::raw_probe_stream(dir, events)
    });
}

/// HS2-QGGGTQ: `failure`, a real-stream stage that reached its bound, with one more round
/// trip timed now on the same raw stream, so a host whose `fseventsd` stalled after the
/// pre-flight is named as the cause (`fseventsd saturated:`) instead of the product.
#[cfg(test)]
pub(crate) fn fsevents_stalled_stage(failure: &str) -> String {
    fsevents_preflight::stalled_stage(failure, |dir, events| {
        hotsheet_jobs::watch::raw_probe_stream(dir, events)
    })
}
pub mod code_review;
pub mod command_cleanup;
mod command_jobs;
pub mod commands;
mod credential_access;
mod credential_cache;
mod custom_views;
pub mod digest_delivery;
pub mod dist_work_loop;
mod dto;
mod events;
mod external_backlinks;
pub mod github_app_config;
mod github_auth_sessions;
mod github_webhooks;
mod health_scan;
mod host_health;
pub mod host_launch_guard;
mod hosting;
mod image_crop_cache;
mod job_notifications;
pub mod job_results;
mod job_watch;
pub mod lifecycle;
pub mod live_history;
pub mod live_record;
pub mod live_state;
mod live_worker_plan;
pub mod mcp_presence;
pub mod media;
mod milestone_gate_watch;
pub mod multistore;
pub mod notification_router;
pub mod notifications;
mod provider_webhooks;
mod remote_change_runtime;
// HS2-H1CSSN: the owner of this server's orchestration loops and threads.
mod enrollment;
pub mod orchestration_tasks;
mod presence;
pub mod project_activity;
pub mod provider_advisory_claims;
mod provider_billing;
mod provider_overlay;
pub mod provider_process_claims;
mod provider_usage;
pub mod provider_write_behind;
pub mod realtime;
pub mod remote_auth;
pub mod repository_browser;
mod repository_freshness;
mod repository_watch_exclusions;
mod request_timing;
mod routes;
pub mod source_revision;
pub mod standby_saver;
pub mod startup_timing;
mod store_watch_scope;
pub mod stuck_causes;
pub mod sync_ai;
pub mod sync_loop;
mod target_store_watch;
#[cfg(unix)]
pub mod terminal_broker;
#[cfg(not(unix))]
#[path = "terminal_broker_windows.rs"]
pub mod terminal_broker;
mod terminal_names;
pub mod tls;
mod token_throttle;
pub mod tool_capacity_signals;
pub mod tts;
pub mod turn_stream;
mod watcher;
mod worklist_refresh;
#[cfg(test)]
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use hotsheet_sync::LockExt;
use std::path::Path as FsPath;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use credential_cache::{CachedSecretStore, ManagedSecretCache};
use multistore::{StoreEntry, StoreHost};

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use hotsheet_index::Index;
use hotsheet_model::{Status, Timestamp, Ulid};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::advisory_claim_ledger::AdvisoryClaimLedger;
use hotsheet_ticketing::provider_outbox::{OutboxAdmission, OutboxError, ProviderOutbox};
use hotsheet_ticketing::{
    FsStore, KeyRegistry, OsKeychain, ProviderConfigRegistry, ProviderPatch, ProviderRegistry,
    Settings,
};
// Wire DTOs are defined once in the engine crate (wire SSOT); re-export for callers.
pub use hotsheet_ticketing::{ApiNote, ApiTicket};

pub use api_error::ApiError;
pub use events::{AssignmentEvent, ChangeEvent};
pub(crate) use events::{EventLog, emit_change};
pub use host_health::capabilities::signed_in_at;
pub use host_health::capacity::{
    CapacitySource, MachineReading, ROOMY_CAPACITY_ENV, RoomyFixtureCapacity, SIGNED_OUT_TOOLS_ENV,
};
use routes::accounts::{
    cancel_github_device_auth, identify_github_account, list_account_github_repositories,
    list_accounts_route, list_github_auth_repositories, list_stores, remove_unused_account_source,
    sign_out_account, start_github_device_auth, wait_github_device_auth,
};
use routes::activity::{
    checkout_activity, checkout_current_diff, ingest_activity, list_activity, list_store_activity,
    post_announce,
};
use routes::auth::require_secret;
use routes::checkout_tickets::{
    act_on_checkout_ticket_attachment, act_on_checkout_ticket_attachment_by_name,
    add_checkout_ticket_attachment, assign_checkout_ticket, batch_update_checkout_tickets,
    close_checkout_ticket, create_checkout_ticket, delete_checkout_ticket_attachment,
    delete_checkout_ticket_note, empty_checkout_trash, get_checkout_ticket,
    get_checkout_ticket_attachment, get_checkout_ticket_attachment_by_name,
    get_checkout_ticket_attachment_original, get_checkout_ticket_attachment_thumbnail,
    get_checkout_ticket_duplicate_backlinks, get_checkout_ticket_note_doctor,
    link_checkout_follow_up, preview_checkout_trash_purge,
    put_checkout_ticket_attachment_thumbnail, rename_checkout_ticket_attachment,
    restore_checkout_ticket, update_checkout_ticket, update_checkout_ticket_attachment_annotations,
    update_checkout_ticket_attachment_markup, update_checkout_ticket_attachment_metadata,
    update_ticket_attachment_annotations,
};
use routes::checkout_workers::{
    checkout_workers, dispatch_worker_plan, get_development_strategy, get_integration_strategies,
    put_development_strategy, put_integration_strategies, replace_worker_plan, worker_plan_events,
};
use routes::checkouts::{
    add_checkout_source, check_checkout_repository_freshness, checkout_attachment_repair,
    checkout_repository_commits, checkout_repository_compaction, checkout_repository_file_action,
    checkout_repository_files, checkout_repository_size, checkout_repository_status,
    checkout_repository_sync, checkout_sync_repair, configure_checkout_repository_remote,
    create_corrupt_ticket_repair, execute_checkout_repository_compaction,
    follow_project_relocation, get_checkout_code_review, get_checkout_ticket_usage,
    initialize_checkout_repository, list_checkout_corrupt_tickets, list_checkout_tickets,
    list_checkouts, open_checkout_code_review, open_checkout_repository_review, open_project,
    prewarm_corrupt_tickets, register_checkout, relink_checkout_git_source, remove_checkout_route,
    remove_checkout_source, repair_corrupt_ticket_attachment_names, resolve_checkout,
    set_checkout_default_source, set_checkout_source_color, set_checkout_source_ticket_prefix,
};
use routes::claims::{
    claim_checkout_next_ticket, claim_checkout_ticket, claim_next_ticket, claim_ticket,
    release_checkout_ticket, release_ticket, renew_checkout_ticket, renew_ticket,
    take_checkout_claim_conflicts, take_claim_conflicts,
};
use routes::guidance::{
    decide_checkout_guidance_recommendation, get_checkout_guidance,
    get_checkout_guidance_interview_preview, get_checkout_guidance_recommendations,
    get_checkout_guidance_review, get_checkout_guidance_rule_preview,
    get_checkout_guidance_updates, get_checkout_rulesync_updates, open_checkout_guidance_interview,
    review_checkout_guidance_batch, submit_checkout_guidance_interview, update_checkout_guidance,
};
use routes::notifiers::{
    delete_notification_channel, delete_notification_rule, get_notification_config,
    list_notification_deliveries, list_notifiers, put_notification_channel,
    put_notification_channel_secret, put_notification_link_base, put_notification_project_timing,
    put_notification_rule, test_notification_channel, trust_notification_channel,
};
use routes::permissions::{
    ask_permission, create_drive_connection, delete_drive_connection,
    discard_checkout_legacy_permissions, discovered_ai_tools_off_runtime, get_ai_settings,
    get_checkout_ai_settings, get_checkout_permission_automation, get_plugin_status,
    interrupt_drive_turn, invalidate_checkout_legacy_permissions, list_ai_tools, list_connections,
    list_drive_sessions, list_permissions, migrate_checkout_permission_automation, now_ms,
    preview_checkout_legacy_permissions, probe_checkout_legacy_permission_host,
    probe_permission_bridge, put_ai_settings, put_checkout_ai_settings,
    put_checkout_permission_automation, send_drive_turn,
};
use routes::project_tools::{
    acknowledge_notification, cancel_checkout_command_run, cancel_command_run, checkout_analytics,
    checkout_confidence_report, checkout_phase_report, confidence_report, get_checkout_command_run,
    get_command_run, list_checkout_command_groups, list_checkout_command_runs,
    list_checkout_commands, list_checkout_custom_views, list_command_groups, list_command_runs,
    list_commands, list_custom_views, list_notifications, phase_report, publish_notification,
    record_checkout_command_launch, record_command_launch, run_checkout_command, run_command,
    save_checkout_command_groups, save_checkout_commands, save_checkout_custom_views,
    save_command_groups, save_commands, save_custom_views, store_ticket_flow_summary,
    synthesize_speech, ticket_flow_summary, usage_metrics_summary,
};
use routes::providers::{
    assign_provider_current_user, assign_provider_ticket, checkout_ticket_copy_route,
    close_provider_ticket, copy_provider_attachment, create_checkout_provider_connection,
    create_provider_connection, create_provider_ticket, delete_provider_connection,
    delete_provider_ticket_note, get_provider_endpoint_review, get_provider_ticket,
    list_checkout_provider_connections, list_checkout_providers, list_provider_ai_feedback,
    list_provider_connections, list_provider_tickets, list_providers, provider_copy_route,
    provider_for, provider_move_route, provider_transfer_error, recover_github_connection,
    report_provider_ticket_not_working, report_provider_ticket_not_working_json,
    restore_provider_ticket, set_checkout_provider_connection_disabled,
    set_provider_connection_disabled, update_checkout_provider_connection,
    update_provider_connection, update_provider_ticket,
};
use routes::store_scoped::{
    UnhostSweep, assign_store_ticket, close_checkout_session, close_store_ticket,
    create_store_ticket, get_store_ticket, resolve_ticket, setup_tool, update_store_ticket,
};
pub use routes::terminals::{
    TerminalAiConnection, TerminalHalt, TerminalHookSource, TerminalQuestion,
    prune_orphaned_terminal_names, release_orphaned_drive_sessions,
    resume_broker_terminal_sessions, resume_claude_usage_follows, resume_codex_session_watches,
    spawn_orphaned_drive_claim_cleanup, stop_claude_usage_follows,
};
pub(crate) use routes::terminals::{
    answer_terminal_question, ask_terminal_question, attach_terminal, choose_feedback_primary,
    clear_feedback_primary, clear_terminal, clear_terminal_halt, connect_terminal_ai,
    disconnect_terminal_ai, get_checkout_terminal_settings, get_checkout_trash_settings,
    get_terminal_limits, get_terminal_settings, halt_terminal, kill_terminal,
    list_permission_rules, list_terminals, open_terminal, open_terminal_impl,
    poll_terminal_question_answer, put_checkout_terminal_settings, put_checkout_trash_settings,
    put_terminal_limits, put_terminal_settings, read_terminal, reconcile_terminal_limits,
    remember_permission_after_allow, rename_terminal, report_claude_activity, report_claude_turn,
    resolve_permission, resolve_terminal_question, revoke_permission_rule, update_permission_rule,
    write_terminal,
};
use routes::ticket_writes::{
    add_store, add_ticket_attachment, assign_ticket, batch_update, close_ticket, create_ticket,
    delete_ticket_note, list_store_tickets, update_ticket,
};
use routes::tickets::{
    compatibility, get_checkout_note_doctor_sweep, get_note_doctor_sweep, get_ticket,
    get_ticket_note_doctor, health, lifecycle_quiescence, lifecycle_restart, list_tickets,
};
use routes::transfer::{copy_ticket_route, move_ticket_route};
pub(crate) use watcher::RepositoryWatchHandle;
pub use watcher::{WatchHandle, spawn_polling_watcher_for_test, spawn_watcher};

#[cfg(test)]
mod checkout_source_hosting_tests;
#[cfg(test)]
mod request_performance_tests;
// HS2-DM0ES8, HS2-YVGXYA: the real native watcher (inotify, ReadDirectoryChangesW) behind
// the change ring. macOS FSEvents keeps its own monitor tests in watcher.rs.
#[cfg(all(test, any(target_os = "linux", windows)))]
mod repository_watch_native_tests;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use time::OffsetDateTime;
use tokio::sync::{Notify, broadcast};

/// Attachment uploads may contain screenshots, recordings, and other binary evidence.
/// Keep this route-specific so ordinary JSON endpoints retain Axum's conservative default.
pub const MAX_ATTACHMENT_BODY_BYTES: usize = 100 * 1024 * 1024;
/// Browser-generated JPEG posters are small even for large source videos.
pub const MAX_VIDEO_POSTER_BODY_BYTES: usize = 5 * 1024 * 1024;

/// Background work a project open schedules and never waits for (HS2-DRWSTR). An
/// [`AppState::with_open_background_hook`] observer sees each start and finish on the
/// background thread that runs the work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenBackgroundWork {
    SetupRefreshStarted,
    SetupRefreshFinished,
    WorklistRegenerationStarted,
    WorklistRegenerationFinished,
}

type OpenBackgroundHook = Arc<dyn Fn(OpenBackgroundWork) + Send + Sync>;

/// A cheap handle that reports open-background work to the test hook, if one is set.
#[derive(Clone)]
pub(crate) struct OpenBackgroundObserver(Option<OpenBackgroundHook>);

impl OpenBackgroundObserver {
    pub(crate) fn notify(&self, work: OpenBackgroundWork) {
        if let Some(hook) = &self.0 {
            hook(work);
        }
    }
}

/// Shared server state (cheaply cloned into each handler).
type LiveProviderCache = Arc<
    Mutex<std::collections::HashMap<String, (String, Arc<dyn hotsheet_ticketing::TicketProvider>)>>,
>;

#[derive(Clone)]
pub struct AppState {
    /// Wakes the checkout-local command recurrence loop after schedule edits.
    pub(crate) command_schedule_kick: Arc<tokio::sync::Notify>,
    remote_runtime: Option<Arc<hotsheet_remotes::RemoteRuntime>>,
    code_plugins: Arc<code_plugins::ServerPluginHost>,
    orchestration_runtime: Option<Arc<hotsheet_orchestration::OrchestrationRuntime>>,
    /// HS2-H1CSSN: this server's orchestration loops and threads, stopped and joined at
    /// shutdown. Every runtime the server builds starts its threads under it.
    orchestration_tasks: Arc<orchestration_tasks::OrchestrationTasks>,
    store: FsStore,
    /// Identity of the primary store at startup. An unscoped route must never silently
    /// switch to a different store placed at the same path (HS2-34XE8B).
    primary_instance_id: Result<String, String>,
    secret: hotsheet_sync::secret::SecretString,
    remote_listener: bool,
    /// HS2-JFEMAR: bounds the failed attempts a peer may make on the unauthenticated
    /// renewal-token route.
    token_failures: Arc<token_throttle::FailureBudget>,
    /// Explicitly enabled server-owned remote browser sessions. Tests opt in with an
    /// isolated path; the real server opens the machine-local catalog at startup.
    remote_auth: Option<remote_auth::RemoteAuth>,
    /// HS2-MSXYJN: the mTLS material directory; `None` means the primary store's own.
    tls_dir: Option<std::path::PathBuf>,
    enrollment: Arc<enrollment::Manager>,
    events: broadcast::Sender<ChangeEvent>,
    index: Arc<Mutex<Index>>,
    /// The primary store's stat-validated corrupt-ticket cache (HS2-KYSBT2), shared with
    /// its hosted entry so the unprefixed and checkout routes see one cache.
    corrupt: Arc<Mutex<hotsheet_ticketing::CorruptTicketCache>>,
    /// The primary store's stat-validated claim-attribution cache (HS2-J5AG96), shared
    /// with its hosted entry.
    claims: Arc<Mutex<hotsheet_ticketing::ClaimCandidateCache>>,
    /// The primary store's index freshness (HS2-3R0C6G), shared with its host entry.
    freshness: Arc<hotsheet_index::IndexFreshness>,
    /// A bounded, sequenced log of recent [`ChangeEvent`]s: the change ring whose cursors the
    /// real-time channels mirror and replay from (HS2-P3P3CC, HS2-X5ARXN).
    event_log: Arc<Mutex<EventLog>>,
    job_watch: Arc<job_watch::JobWatch>,
    /// HS2-QFCZFM: each checkout's last remote-tip observation, checked on events only.
    repository_freshness: Arc<repository_freshness::RepositoryFreshness>,
    remote_changes: remote_change_runtime::RemoteChanges,
    /// Identity of this server's in-memory change ring (HS2-BMBWF9).
    change_epoch: Ulid,
    /// The shared real-time channels (HS2-78H260): `/rt/{channel}/ws` and `/rt/{channel}/poll`.
    realtime: Arc<realtime::Realtime>,
    /// Every store this machine server hosts (HS2-87). The primary `store` is registered
    /// here as the default entry; additional stores are added via `POST /stores`.
    host: StoreHost,
    injected_providers: ProviderRegistry,
    /// Reuse live provider adapters so short-lived read caches span checkout requests.
    live_providers: LiveProviderCache,
    external_backlinks: Arc<external_backlinks::ExternalBacklinks>,
    /// Recent GitHub delivery ids and per-issue revisions, bounded in github_webhooks.
    webhook_deliveries: github_webhooks::DeliveryState,
    /// Experimental durable Jira field-edit admission. None keeps every existing write synchronous.
    jira_outbox: Option<Arc<Mutex<ProviderOutbox>>>,
    /// Wakes the Jira dispatch loop on admission, retry, or discard (HS2-SDDD2A).
    jira_dispatch_wake: Arc<tokio::sync::Notify>,
    advisory_claim_ledger: Option<Arc<Mutex<AdvisoryClaimLedger>>>,
    /// One Keychain read per managed sign-in per metadata revision, shared by requests.
    managed_secrets: ManagedSecretCache,
    /// Keeps the fs-watchers of `POST /stores`-registered stores alive, by store id (the
    /// default store's watcher is held by the server binary). Removing one stops it.
    watchers: Arc<Mutex<std::collections::HashMap<String, WatchHandle>>>,
    /// Which checkouts some client has open, from live change-stream leases (HS2-ARJ9J1).
    presence: presence::Presence,
    /// Live `hotsheet-mcp` leases (HS2-HNXE38), separate from hook-reported AI connections.
    mcp_presence: Arc<Mutex<mcp_presence::McpPresenceRegistry>>,
    /// The host health monitor the sampler feeds (HS2-DTAVQA).
    host_health: Arc<host_health::HostHealth>,
    provider_usage: Arc<provider_usage::ProviderUsage>,
    /// On-demand capacity readings for orchestration (HS2-J8PRTV).
    capacity: Arc<host_health::capacity::Capacity>,
    /// Stores hosted because a project opened them: the only ones unhosted again once no open
    /// checkout references them. The default and startup-configured stores stay hosted.
    project_hosted: Arc<Mutex<std::collections::HashSet<String>>>,
    /// When the next unhost sweep is due, and the wake-up for an earlier request.
    unhost_sweep: Arc<UnhostSweep>,
    /// One bounded monitor per open code checkout. It emits only invalidation events;
    /// clients obtain the authoritative status through the existing endpoint.
    repository_watchers: Arc<Mutex<std::collections::HashMap<String, RepositoryWatchHandle>>>,
    /// Server-owned GitHub device flows. Browser clients see only user codes and terminal
    /// states; OAuth device/access/refresh tokens never cross this boundary.
    /// Only in-flight flows count as active work; finished ones are pruned on access (HS2-NNWG8H).
    github_auth_sessions: Arc<github_auth_sessions::GitHubAuthSessions>,
    /// Whether a `POST /stores`-registered store gets a **file-backed** index
    /// (`${HOTSHEET_HOME}/index/<id>.v<schema>.sqlite`, persists + restores) or an in-memory one.
    /// Off by default so tests stay hermetic (they never touch the machine home); the
    /// server binary turns it on for a real run.
    persist_indexes: bool,
    /// The machine server's coordinates, set after bind in a real run (HS2-87, topology A):
    /// when present, every hosted store gets a per-store discovery instance file pointing
    /// here, so `lifecycle::find_instance(storeX)` resolves to this one machine server for
    /// each project it hosts. `None` in tests (they never write under the machine home).
    instance: Arc<Mutex<Option<InstanceMeta>>>,
    /// Keeps the per-store instance-file guards alive, by store root; they remove their files
    /// on shutdown or when the store is unhosted.
    instance_guards: Arc<Mutex<std::collections::HashMap<String, lifecycle::InstanceGuard>>>,
    /// Per-hosted-store index-writer locks (HS2-AYCA1W). The primary `store`'s lock is held
    /// by the server binary (main.rs); this holds one for every *additional* hosted store, so
    /// no second machine server double-writes a registered store's index. Real-run only (a
    /// held lock touches the machine home) — acquired in `register_store_instance`.
    writer_locks: Arc<Mutex<std::collections::HashMap<String, lifecycle::WriterLock>>>,
    /// A "kick" to the background sync loop (HS2-731C2X): a server write signals it so local
    /// changes push promptly rather than waiting for the next interval. `None` until the
    /// loop is spawned (tests don't run it).
    /// A CLI write asks for one store (HS2-D9ZGAE); a server write wakes every store.
    sync_kick: Arc<Mutex<Option<std::sync::mpsc::Sender<sync_loop::SyncKick>>>>,
    /// Recently indexed server writes, used to distinguish their filesystem echo from
    /// an external edit that happens to match the current index hash.
    local_write_hashes: LocalWriteHashes,
    /// External already-indexed writes announced recently, so repeated file events for one
    /// write announce it once (HS2-G3HJZH).
    external_announcements: ExternalAnnouncements,
    /// Tickets whose index write failed (HS2-JD7TK0), keyed by store URL id. Shared with
    /// each store watcher, which retries them on a bounded backoff (HS2-5BAEX9); the
    /// store's next server write also retries them first.
    index_repairs: events::IndexRepairs,
    /// Coalesces the checkout worklist regeneration a write triggers onto one background
    /// worker, off the request path (HS2-Z99TJN).
    worklist_refresher: worklist_refresh::WorklistRefresher,
    /// The live permission bridge (HS2-9R9YZW): a driven tool blocks on it; a client answers
    /// over `GET/POST /permissions`. A `permission_asked` nudge rides the event bus so
    /// clients know to fetch + answer. Empty (headless auto-nothing) until seeded.
    permissions: Arc<hotsheet_aitools::SharedPermissionBridge>,
    /// Where `Always` allow-rules persist (a store-local JSON file), so remembered answers
    /// survive a restart. `None` in tests (they don't touch disk for rules).
    permission_rule_paths: Arc<Mutex<std::collections::HashMap<String, std::path::PathBuf>>>,
    /// While startup loads the legacy vault off-thread, no route may retry Keychain on
    /// an HTTP worker or offer a durable answer (HS2-Q7R2RM).
    permission_rules_loading: Arc<AtomicBool>,
    credential_access: Arc<credential_access::CredentialAccess>,
    /// One-time Allows whose reviewed persistent rule is still being composed (HS2-WZK2QK).
    permission_rule_continuations: Arc<
        Mutex<
            std::collections::HashMap<
                u64,
                (hotsheet_aitools::PermissionRequest, std::time::Instant),
            >,
        >,
    >,
    /// The **shared** connection registry for the driving loop (HS2-TCV3BF): each ticket the
    /// server is driving registers here for its turn, so `GET /connections` shows what's
    /// live and (once driving is concurrent) the in-flight bound can consult busy state.
    drive_registry: Arc<Mutex<hotsheet_aitools::ConnectionRegistry>>,
    /// Session-push adapters for live AI terminals, keyed by terminal (= connection) id
    /// (HS2-PEJ962): `POST /connections/{id}/message` delivers through them. An entry exists
    /// only while its terminal lives and only for tools whose manifest declares a supported
    /// `[session_push]` mechanism.
    session_pushes: routes::session_messages::SessionPushes,
    /// HS2-NEHY0F: prompts for ticket terminals whose tool cannot take messages yet, keyed by
    /// terminal id; a readiness event delivers each once.
    ticket_terminal_prompts: routes::ticket_terminals::PendingPrompts,
    /// HS2-25TP3N: one in-flight delivery per human note, shared by cloned route state.
    feedback_notification_reservations: routes::feedback_session::Reservations,
    /// Per-tool binary overrides for hook-reported session-push adapters (`codex queue`);
    /// empty resolves each plugin's `[launch] program` on `PATH` (HS2-FKM97G).
    session_push_programs: Arc<std::collections::HashMap<String, std::path::PathBuf>>,
    /// The in-process PTY manager (HS2-10) exposed over HTTP (HS2-A6R5QV): open/list/input/
    /// read/kill terminals. Lazy — a terminal spawns on first `POST /terminals`. Used unless
    /// the detached broker is enabled.
    terminals: Arc<hotsheet_terminals::TerminalManager>,
    /// The server enables the **detached broker** by default on Unix. It keeps PTYs alive
    /// across restarts and handles `/terminals` requests when enabled (HS2-ERT00F).
    terminal_broker: Option<terminal_broker::TerminalBroker>,
    /// Search roots for third-party plugins; embedded first-party plugins are always present.
    plugin_dirs: Arc<Vec<std::path::PathBuf>>,
    /// Runtime AI model catalogs keyed by plugin id and installed runtime version, plus a
    /// short-lived memo of the last full discovery (HS2-QV8B7R). The manifest remains the
    /// fallback for unsupported or unavailable capabilities.
    model_catalogs: Arc<Mutex<ai_tool_discovery::AiToolDiscoveryCache>>,
    /// Bumped by anything that changes tool installation or plugin state; a discovery memo
    /// scanned under an older generation is never served (HS2-QV8B7R).
    ai_tool_generation: Arc<AtomicU64>,
    /// Memo lifetime and scan behind AI-tool discovery; injectable for hermetic tests
    /// (HS2-BK350W).
    ai_tool_discovery: Arc<ai_tool_discovery::AiToolDiscoveryConfig>,
    /// Checkout ids with a background setup refresh in flight; repeated opens coalesce.
    setup_refreshes: Arc<Mutex<std::collections::HashSet<String>>>,
    /// HS2-K99RB5: the "ask first" setup refresh a person denied, by checkout id, as the
    /// plan fingerprint denied. That exact update is not asked about again until the
    /// update changes, the setting changes, or this server restarts.
    setup_refresh_denied: Arc<Mutex<std::collections::HashMap<String, String>>>,
    /// Test observer of a project open's background work (HS2-DRWSTR); `None` in production.
    open_background_hook: Option<OpenBackgroundHook>,
    /// Public URL injected into manifest-launched terminal tools for permission route-back.
    terminal_server_url: Arc<Mutex<Option<String>>>,
    /// AI sessions in terminals that halted on an API error, by terminal id (HS2-HJ4D1H).
    terminal_halts: Arc<Mutex<std::collections::HashMap<String, TerminalHalt>>>,
    /// Claude questions currently waiting in a terminal (HS2-KP9K85).
    terminal_questions: Arc<Mutex<std::collections::HashMap<String, TerminalQuestion>>>,
    /// Wakes the hooks' question long polls on every question change (HS2-6D7454).
    terminal_question_changed: Arc<tokio::sync::Notify>,
    /// AI sessions whose Hot Sheet hooks reported in from a terminal, by terminal id (HS2-EV1XK3).
    terminal_ai_connections: Arc<Mutex<std::collections::HashMap<String, TerminalAiConnection>>>,
    terminal_provider_usage: Arc<routes::terminals::provider_usage::TerminalProviderUsage>,
    /// HS2-6ZBZ9V: each driven connection's latest conversation context.
    drive_provider_usage: Arc<routes::drive_provider_usage::DriveProviderUsage>,
    /// HS2-1Z17A4: the file-event stream transcript follows start on in a test; `None`
    /// (always, outside tests) is the platform's own.
    transcript_stream: Option<hotsheet_jobs::watch::InProcessStream>,
    /// Per-terminal follows of a native Claude session's transcript for continuous usage
    /// (HS2-SSMDQ1). Dropping an entry stops its watcher.
    claude_usage_follows: Arc<
        Mutex<
            std::collections::HashMap<String, routes::terminals::claude_usage::ClaudeUsageFollow>,
        >,
    >,
    /// HS2-H3S7YQ: each project's person-chosen feedback-primary terminal, in memory only.
    pub(crate) feedback_primary_choices: routes::feedback_session::PrimaryChoices,
    /// Last trusted hook report for each live terminal, retained after SessionEnd for diagnosis.
    terminal_ai_last_reports: Arc<Mutex<std::collections::HashMap<String, TerminalAiConnection>>>,
    /// HS2-2AN9C8: Claude and Codex turn state their hooks and rollouts report, which
    /// overrides the OSC 133 busy inference neither tool feeds.
    terminal_hook_turns: Arc<Mutex<routes::terminals::hook_turns::HookTurns>>,
    /// HS2-23G0Z8: which lost-claim notices each terminal session was pushed or holds for its
    /// tool-boundary hook, in memory only.
    claim_notices: Arc<claim_conflict_push::ClaimNotices>,
    /// Per-terminal follows of a Codex session's own rollout, for halt detection and usage
    /// (HS2-CYHAWB). Dropping an entry stops its watcher.
    codex_session_watches: Arc<
        Mutex<std::collections::HashMap<String, routes::terminals::codex_watch::CodexSessionWatch>>,
    >,
    /// HS2-G5FYP6: watches on the tickets of followed checkouts' linked Git stores that
    /// this server does not host, kept while run followers' target feeds ask.
    target_store_watches: Arc<target_store_watch::TargetStoreWatches>,
    /// HS2-XA9DZA: watches on the remote-tracking refs of followed checkouts, so a push
    /// made from one reaches its run followers as an event.
    code_ref_watches: Arc<code_ref_watch::CodeRefWatches>,
    /// The `CODEX_HOME` a Codex session that reported none runs under; `None` is the user's
    /// default home (hermetic tests point it at an empty directory).
    default_codex_home: Option<Arc<std::path::PathBuf>>,
    /// The home the macOS screen saver's snapshot locations derive from; `None` reads
    /// `HOTSHEET_SCREENSAVER_HOME` or `$HOME` (a test gives each server its own; HS2-MC2PSC).
    screensaver_home: Option<Arc<std::path::PathBuf>>,
    /// HS2-VZ194K: how many screen saver snapshot writes this server finished, so a reader
    /// can wait on the write itself rather than on the platform's file events.
    screensaver_writes: Arc<tokio::sync::watch::Sender<u64>>,
    /// Machine-local checkout discovery. Checkout ids identify working directories and
    /// are intentionally separate from store ids and server authentication tokens.
    checkout_registry: hotsheet_ticketing::checkouts::CheckoutRegistry,
    /// The machine-local Hot Sheet home (`${HOTSHEET_HOME:-~/.hotsheet2}`), resolved once at
    /// construction. Every machine-local path this state reads or writes (instance files,
    /// index-writer locks, file-backed indexes, `stores.json`, key metadata) derives from it,
    /// so tests inject a directory with [`AppState::with_machine_home`] instead of mutating
    /// the process-global environment (HS2-NYZ3PS).
    machine_home: Arc<std::path::PathBuf>,
    /// Machine-local cache root (video posters), resolved once at construction and
    /// injectable for hermetic tests (HS2-FQEESP).
    cache_dir: Arc<std::path::PathBuf>,
    commands: commands::CommandManager,
    command_jobs: Arc<command_jobs::ProgramJobs>,
    notifications: notifications::NotificationHub,
    /// Notifier plugin routing state: cooldowns, ticket snapshots, test overrides (HS2-R5HTZN).
    notification_delivery: notification_router::NotificationDelivery,
    /// Per-store live snapshots pushed to glance surfaces (HS2-JTTQMY).
    live_states: live_state::LiveStates,
    /// The latest reported CI run per checkout (HS2-M8HHEA).
    ci_reports: ci_status::CiReports,
    /// Followers of reported GitHub Actions runs still in flight (HS2-CC7TCB).
    ci_follow: ci_follow::CiFollow,
    /// The last recorded overnight state per store (HS2-9AN4DN).
    live_history: Arc<live_history::LiveHistory>,
    tts: tts::TtsProviders,
    source_revision: source_revision::SourceRevisionMonitor,
    /// Who launched this server process, reported by `/health`, `/compatibility`, and every
    /// instance registration so a maintainer can see which host owns the machine server
    /// (HS2-GWFEAA). Set once by the binary before publishing instances.
    launcher: Arc<Mutex<String>>,
    /// HS2-QPJQ7A: the remote listener's URL when it is paired with a local listener.
    remote_listener_url: Arc<Mutex<Option<String>>>,
    /// Candidate windows for the built-in deterministic local adapter. Project-attributed
    /// events are keyed by checkout and re-read that checkout's machine-local settings on
    /// every event; unattributed legacy events retain store-only compatibility behavior.
    activity_distillation:
        Arc<Mutex<std::collections::HashMap<String, hotsheet_ticketing::DistillationPipeline>>>,
    /// Per-session admission state keeps a noisy tool from flooding disk or live clients.
    activity_volume: Arc<Mutex<hotsheet_ticketing::ActivityVolumeGuard>>,
    /// Human/client-owned AI connections, separate from the autonomous work queue.
    client_drives: client_drive::ClientDriveManager,
    /// Coordinates client-requested upgrades. Mutation admission closes atomically before
    /// quiescence is checked, so no new write or process launch can race a safe restart.
    lifecycle: Arc<LifecycleControl>,
    /// Single-flight, bounded primary-store listing behind `GET /health` (HS2-9PPDR1).
    health_scan: Arc<health_scan::HealthScan>,
}

type LocalWriteKey = (String, String, String);
type LocalWriteHashes = Arc<Mutex<std::collections::HashMap<LocalWriteKey, std::time::Instant>>>;
/// `(store id, ticket id)` → the content hash last announced for an external write the CLI had
/// already indexed, and when (HS2-G3HJZH). One write's several file events announce once.
type ExternalAnnouncements =
    Arc<Mutex<std::collections::HashMap<(String, String), (String, std::time::Instant)>>>;

#[derive(Default)]
struct LifecycleControl {
    quiescing: AtomicBool,
    active_mutations: AtomicUsize,
    active_background: AtomicUsize,
    shutdown: Notify,
    /// Set once the process has begun its bounded shutdown drain (HS2-W1KJR4). Long waits
    /// (`/permissions/ask`, `/rt/{channel}/poll`) end promptly instead of holding the drain open.
    stopping: AtomicBool,
    stopping_changed: Notify,
    /// Wakes background work that found mutation admission closed by a restart or compaction
    /// check once admission reopens (HS2-CT4RBG).
    admission_reopened: Notify,
}

impl LifecycleControl {
    /// Reopen mutation admission after a refused restart or a finished compaction, and wake
    /// background work that is waiting for it (HS2-CT4RBG).
    fn reopen_admission(&self) {
        self.quiescing.store(false, Ordering::Release);
        self.admission_reopened.notify_waiters();
    }
}

#[derive(Debug, Clone, Serialize)]
struct QuiescenceBlocker {
    kind: &'static str,
    count: usize,
}

#[derive(Debug, Clone, Serialize)]
struct QuiescenceReport {
    quiescent: bool,
    blockers: Vec<QuiescenceBlocker>,
}

/// The machine server's coordinates, shared by every hosted store's discovery instance file.
#[derive(Clone)]
struct InstanceMeta {
    url: String,
    /// HS2-DGMK06: redacting, so a future `derive(Debug)` or log line cannot print it.
    secret: hotsheet_sync::secret::SecretString,
    started_at: String,
    /// Registration identity shared by every hosted store's discovery file (HS2-GWFEAA).
    build_revision: Option<String>,
    executable: Option<String>,
    launcher: String,
    remote_url: Option<String>,
}

/// The launcher label a server reports when nobody named one (HS2-GWFEAA).
pub const UNSPECIFIED_LAUNCHER: &str = "unspecified";

impl AppState {
    /// The shared real-time channels producers publish on (HS2-78H260).
    #[must_use]
    pub fn realtime(&self) -> &realtime::Realtime {
        &self.realtime
    }

    /// State over a store + a prepared index, guarded by `secret`. The caller decides
    /// whether the index is in-memory or file-backed (`Index::open_reconciled`).
    pub fn with_index(store: FsStore, secret: String, index: Index) -> Self {
        // HS2-45SNE9: every server, embedded ones included, drives these tools natively.
        hotsheet_ai_drive::install();
        // HS2-PT5ZYX: and every server, embedded ones included, lists the first-party
        // notifiers.
        hotsheet_notifiers::install();
        // HS2-4B8S1X: and runs v1 claim backends in process when its packaged bridge does
        // not take an operation.
        hotsheet_claim_backends::install();
        let store = store.with_deferred_push().with_background_autocommit();
        let primary_instance_id = store
            .metadata()
            .and_then(|metadata| match metadata.instance_id {
                Some(id) => Ok(id),
                None => store.ensure_instance_id(),
            })
            .map_err(|error| error.to_string());
        let machine_home = hotsheet_plugins::hotsheet_home();
        let (events, _) = broadcast::channel(256);
        let index = Arc::new(Mutex::new(index));
        let corrupt = Arc::default();
        let claims = Arc::default();
        let freshness: Arc<hotsheet_index::IndexFreshness> = Arc::default();
        let host = StoreHost::new();
        // The primary store is the default hosted entry (shares the same index Arc, so
        // the unprefixed routes and /stores/{default}/… see one index).
        let primary = StoreEntry {
            instance_id: primary_instance_id.as_ref().ok().cloned(),
            store: store.clone(),
            index: index.clone(),
            corrupt: Arc::clone(&corrupt),
            claims: Arc::clone(&claims),
            freshness: Arc::clone(&freshness),
        };
        host.register(primary.clone());
        prewarm_corrupt_tickets(primary);
        let realtime = Arc::new(realtime::Realtime::default());
        let change_epoch = Ulid::new();
        let event_log = Arc::new(Mutex::new(EventLog::mirrored(
            Arc::clone(&realtime),
            change_epoch.to_string(),
        )));
        // A permission request enqueued by a driven tool pushes a `permission_asked` nudge
        // over the event bus (WS + long-poll ring), so clients fetch + answer it.
        let permissions = Arc::new(hotsheet_aitools::SharedPermissionBridge::default());
        {
            let events = events.clone();
            let log = event_log.clone();
            permissions.set_on_pending(move |req| {
                let ev = ChangeEvent {
                    live: None,
                    cursor: None,
                    store: req.project.clone(),
                    kind: "permission_asked".to_string(),
                    id: req.id.to_string(),
                    slug: req.tool.clone(),
                    message: None,
                    activity: None,
                    assignment: None,
                    turn: None,
                    milestone: None,
                };
                emit_change(&log, &events, ev);
            });
        }
        {
            let events = events.clone();
            let log = event_log.clone();
            permissions.set_on_removed(move |req| {
                emit_change(
                    &log,
                    &events,
                    ChangeEvent {
                        live: None,
                        cursor: None,
                        store: req.project.clone(),
                        kind: "permission_resolved".into(),
                        id: req.id.to_string(),
                        slug: req.tool.clone(),
                        message: None,
                        activity: None,
                        assignment: None,
                        turn: None,
                        milestone: None,
                    },
                );
            });
        }
        let command_defs =
            hotsheet_ticketing::commands::from_settings(&Settings::new(store.root()))
                .unwrap_or_default();
        let command_event_log = event_log.clone();
        let command_events = events.clone();
        let commands = commands::CommandManager::new(store.root().to_path_buf(), command_defs)
            .with_on_change(Arc::new(move |run| {
                emit_change(
                    &command_event_log,
                    &command_events,
                    ChangeEvent {
                        live: None,
                        cursor: None,
                        store: run.project.clone(),
                        kind: "command_updated".into(),
                        id: run.id,
                        slug: run.command_id,
                        message: Some(run.state),
                        activity: None,
                        assignment: None,
                        turn: None,
                        milestone: None,
                    },
                );
            }));
        let code_plugins = Arc::new(code_plugins::ServerPluginHost::new(
            &machine_home,
            event_log.clone(),
            events.clone(),
        ));
        Self {
            command_schedule_kick: Arc::new(tokio::sync::Notify::new()),
            job_watch: Arc::default(),
            repository_freshness: Arc::default(),
            remote_changes: Default::default(),
            store,
            remote_runtime: None,
            code_plugins,
            orchestration_runtime: None,
            orchestration_tasks: Arc::default(),
            primary_instance_id,
            secret: secret.into(),
            remote_listener: false,
            token_failures: Arc::default(),
            remote_auth: None,
            tls_dir: None,
            enrollment: Arc::default(),
            events,
            index,
            corrupt,
            claims,
            freshness,
            event_log,
            change_epoch,
            realtime,
            host,
            injected_providers: ProviderRegistry::default(),
            live_providers: Arc::default(),
            external_backlinks: Arc::default(),
            webhook_deliveries: github_webhooks::DeliveryState::default(),
            jira_outbox: None,
            jira_dispatch_wake: Arc::default(),
            advisory_claim_ledger: None,
            managed_secrets: ManagedSecretCache::default(),
            watchers: Arc::default(),
            presence: presence::Presence::default(),
            mcp_presence: Arc::default(),
            host_health: Arc::default(),
            provider_usage: Arc::default(),
            capacity: Arc::default(),
            project_hosted: Arc::default(),
            unhost_sweep: Arc::default(),
            repository_watchers: Arc::new(Mutex::new(std::collections::HashMap::new())),
            github_auth_sessions: Arc::default(),
            persist_indexes: false,
            instance: Arc::new(Mutex::new(None)),
            instance_guards: Arc::default(),
            writer_locks: Arc::default(),
            sync_kick: Arc::new(Mutex::new(None)),
            local_write_hashes: Default::default(),
            external_announcements: Default::default(),
            index_repairs: Default::default(),
            worklist_refresher: Default::default(),
            permissions,
            permission_rule_paths: Arc::new(Mutex::new(std::collections::HashMap::new())),
            permission_rules_loading: Arc::new(AtomicBool::new(false)),
            credential_access: Arc::default(),
            permission_rule_continuations: Arc::new(Mutex::new(std::collections::HashMap::new())),
            // A generous busy window: a driven turn heartbeats via the local registry, but
            // the shared one tracks "currently driving" by registration, not the window.
            drive_registry: Arc::new(Mutex::new(hotsheet_aitools::ConnectionRegistry::new(
                60_000,
            ))),
            session_pushes: Arc::default(),
            ticket_terminal_prompts: Arc::default(),
            feedback_notification_reservations: Arc::default(),
            session_push_programs: Arc::default(),
            terminals: Arc::new(hotsheet_terminals::TerminalManager::new()),
            terminal_broker: None,
            plugin_dirs: Arc::new(hotsheet_plugins::default_dirs()),
            model_catalogs: Arc::default(),
            ai_tool_generation: Arc::default(),
            ai_tool_discovery: Arc::default(),
            setup_refreshes: Arc::new(Mutex::new(std::collections::HashSet::new())),
            setup_refresh_denied: Arc::default(),
            open_background_hook: None,
            terminal_server_url: Arc::new(Mutex::new(None)),
            terminal_halts: Arc::new(Mutex::new(std::collections::HashMap::new())),
            terminal_questions: Arc::new(Mutex::new(std::collections::HashMap::new())),
            terminal_question_changed: Arc::new(tokio::sync::Notify::new()),
            terminal_ai_connections: Arc::new(Mutex::new(std::collections::HashMap::new())),
            terminal_provider_usage: Arc::default(),
            drive_provider_usage: Arc::default(),
            transcript_stream: None,
            claude_usage_follows: Arc::default(),
            feedback_primary_choices: Arc::default(),
            terminal_ai_last_reports: Arc::new(Mutex::new(std::collections::HashMap::new())),
            terminal_hook_turns: Arc::default(),
            claim_notices: Arc::default(),
            codex_session_watches: Arc::default(),
            target_store_watches: Arc::default(),
            code_ref_watches: Arc::default(),
            default_codex_home: None,
            screensaver_home: None,
            screensaver_writes: Arc::new(tokio::sync::watch::Sender::new(0)),
            checkout_registry: hotsheet_ticketing::checkouts::CheckoutRegistry::new(
                machine_home.join("checkouts.json"),
            ),
            machine_home: Arc::new(machine_home),
            cache_dir: Arc::new(media::default_cache_root()),
            commands,
            command_jobs: Arc::default(),
            notifications: Default::default(),
            notification_delivery: Default::default(),
            live_states: Default::default(),
            ci_reports: Default::default(),
            ci_follow: Default::default(),
            live_history: Arc::default(),
            tts: Default::default(),
            source_revision: source_revision::SourceRevisionMonitor::current_build(),
            launcher: Arc::new(Mutex::new(UNSPECIFIED_LAUNCHER.to_owned())),
            remote_listener_url: Arc::new(Mutex::new(None)),
            activity_distillation: Arc::new(Mutex::new(std::collections::HashMap::new())),
            activity_volume: Arc::new(Mutex::new(
                hotsheet_ticketing::ActivityVolumeGuard::default(),
            )),
            client_drives: client_drive::ClientDriveManager::default(),
            lifecycle: Arc::new(LifecycleControl::default()),
            health_scan: Arc::default(),
        }
    }

    /// Start the hosting machine's native Job change stream (HS2-WPFWS8).
    /// Idempotent; embedded API users also initialize it on their first Job request.
    pub fn start_job_watcher(&self) -> std::io::Result<()> {
        if self.is_stopping() {
            return Ok(());
        }
        self.job_watch.ensure(
            self.machine_home(),
            &self.event_log,
            &self.events,
            &self.remote_changes,
        )
    }

    /// Follow the remote-change registry and own its optional connection hub.
    pub fn start_remote_change_hub(&self) -> tokio::task::JoinHandle<()> {
        self.remote_changes.start(self.clone())
    }

    /// Resolves when an authenticated client has atomically entered quiescence and asked
    /// this process to restart. The binary races this with SIGTERM/Ctrl-C.
    pub async fn shutdown_requested(&self) {
        self.lifecycle.shutdown.notified().await;
    }

    /// Enter the shutdown drain (HS2-W1KJR4): the listener stops accepting and every
    /// long-lived request waiting in [`Self::stopping`] is told to finish now. Idempotent.
    pub fn begin_stopping(&self) {
        if !self.lifecycle.stopping.swap(true, Ordering::AcqRel) {
            self.lifecycle.stopping_changed.notify_waiters();
        }
        // HS2-H1CSSN: orchestration threads wait on their own stop token.
        self.orchestration_tasks.stop();
        self.command_jobs.stop();
        self.job_watch.stop();
    }

    /// HS2-YT619Z: wait for this server's owned program Jobs to stop and settle.
    pub fn wait_for_program_jobs(&self, grace: std::time::Duration) -> bool {
        self.command_jobs.wait(grace)
    }

    /// HS2-H1CSSN: this server's orchestration loops and threads.
    pub fn orchestration_tasks(&self) -> &Arc<orchestration_tasks::OrchestrationTasks> {
        &self.orchestration_tasks
    }

    /// HS2-H1CSSN: begin stopping, then wait at most `grace` for every orchestration
    /// loop and thread to end.
    pub async fn shutdown_orchestration(
        &self,
        grace: std::time::Duration,
    ) -> orchestration_tasks::OrchestrationShutdown {
        self.begin_stopping();
        self.orchestration_tasks.shutdown(grace).await
    }

    /// Whether [`Self::begin_stopping`] has been called.
    pub fn is_stopping(&self) -> bool {
        self.lifecycle.stopping.load(Ordering::Acquire)
    }

    /// Resolves once the server is stopping (immediately if it already is). Long waits
    /// race this so an open hook or long poll cannot hold graceful shutdown open forever.
    pub async fn stopping(&self) {
        loop {
            let notified = self.lifecycle.stopping_changed.notified();
            let mut notified = std::pin::pin!(notified);
            // Register before checking the flag so a concurrent `begin_stopping` is never
            // missed between the check and the wait.
            notified.as_mut().enable();
            if self.is_stopping() {
                return;
            }
            notified.await;
        }
    }

    /// Resolves once mutation admission is open (immediately if it is): background work that
    /// found it closed by a restart or compaction check waits here (HS2-CT4RBG).
    pub(crate) async fn admission_open(&self) {
        loop {
            let notified = self.lifecycle.admission_reopened.notified();
            let mut notified = std::pin::pin!(notified);
            // Register before checking, so a reopen between the check and the wait is not missed.
            notified.as_mut().enable();
            if !self.lifecycle.quiescing.load(Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    }

    /// Remove every discovery instance file and release every hosted store's index-writer
    /// lock now, instead of waiting for the last `AppState` clone to drop (HS2-W1KJR4).
    /// Connection tasks and blocking work can outlive the listener; the files must not.
    pub fn release_instances(&self) {
        let guards: Vec<_> = self
            .instance_guards
            .with_lock(|g| g.drain().map(|(_, guard)| guard).collect());
        let locks: Vec<_> = self
            .writer_locks
            .with_lock(|w| w.drain().map(|(_, lock)| lock).collect());
        drop((guards, locks));
    }

    fn quiescence_report(&self) -> QuiescenceReport {
        let mut blockers = Vec::new();
        let active_mutations = self.lifecycle.active_mutations.load(Ordering::Acquire);
        if active_mutations > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "mutations",
                count: active_mutations,
            });
        }
        let active_background = self.lifecycle.active_background.load(Ordering::Acquire);
        if active_background > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "background_tasks",
                count: active_background,
            });
        }
        let commands = self
            .commands
            .list_all()
            .into_iter()
            .filter(|run| run.state == "running")
            .count();
        if commands > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "commands",
                count: commands,
            });
        }
        let jobs = self.command_jobs.active();
        if jobs > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "jobs",
                count: jobs,
            });
        }
        let setup_refreshes = self.setup_refreshes.with_lock(|set| set.len());
        if setup_refreshes > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "setup_refreshes",
                count: setup_refreshes,
            });
        }
        let driven_turns = self.drive_registry.with_lock(|reg| reg.count());
        if driven_turns > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "driven_turns",
                count: driven_turns,
            });
        }
        let client_turns = self
            .client_drives
            .list()
            .into_iter()
            .filter(|connection| connection.busy)
            .count();
        if client_turns > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "client_turns",
                count: client_turns,
            });
        }
        let permissions = self.permissions.pending().len();
        if permissions > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "permissions",
                count: permissions,
            });
        }
        // HS2-NNWG8H: finished or expired device flows never block; this check prunes them.
        let github_auth = self.github_auth_sessions.in_flight();
        if github_auth > 0 {
            blockers.push(QuiescenceBlocker {
                kind: "github_auth",
                count: github_auth,
            });
        }
        if self.terminal_broker.is_none() {
            self.terminals.reap();
            let terminals = self.terminals.live_count();
            if terminals > 0 {
                blockers.push(QuiescenceBlocker {
                    kind: "terminals",
                    count: terminals,
                });
            }
        }
        QuiescenceReport {
            quiescent: blockers.is_empty(),
            blockers,
        }
    }

    /// Root every machine-local path at `home` instead of `${HOTSHEET_HOME}` (hermetic
    /// tests; HS2-NYZ3PS). Also re-derives the checkout registry and plugin search dirs
    /// from it, so call this **before** [`Self::with_checkout_registry`] /
    /// [`Self::with_plugin_dirs`] when overriding those too.
    pub fn with_machine_home(mut self, home: impl Into<std::path::PathBuf>) -> Self {
        let home = home.into();
        self.checkout_registry =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
        self.plugin_dirs = Arc::new(vec![home.join("plugins")]);
        self.code_plugins = Arc::new(code_plugins::ServerPluginHost::new(
            &home,
            self.event_log.clone(),
            self.events.clone(),
        ));
        self.machine_home = Arc::new(home);
        self.managed_secrets = ManagedSecretCache::default();
        self.remote_runtime = None;
        self.orchestration_runtime = None;
        self.remote_auth = None;
        self
    }

    /// Enable remote browser authorization with a durable machine-local catalog.
    /// A corrupt catalog fails startup rather than silently forgetting revocations.
    pub fn with_remote_auth(mut self, path: impl Into<std::path::PathBuf>) -> anyhow::Result<Self> {
        let identity =
            hotsheet_ticketing::remote_servers::server_identity(self.machine_home(), || {
                ulid::Ulid::new().to_string()
            })?;
        self.remote_auth = Some(remote_auth::RemoteAuth::open(path, &identity.server_id)?);
        Ok(self)
    }

    /// Enable remote browser authorization with this machine's one session catalog,
    /// `<machine home>/remote-auth/machine.json`, merging the per-store catalogs written
    /// before HS2-YDDPN4. A paired device then works whichever primary store the machine
    /// server was started on. HS2-Q5FFWN: the catalog is watched, so a change another server
    /// on this machine makes to the device list wakes this server's device-list long polls.
    pub fn with_machine_remote_auth(mut self) -> anyhow::Result<Self> {
        let identity =
            hotsheet_ticketing::remote_servers::server_identity(self.machine_home(), || {
                ulid::Ulid::new().to_string()
            })?;
        self.remote_auth = Some(
            remote_auth::RemoteAuth::open_machine(self.machine_home(), &identity.server_id)?
                .watching(),
        );
        Ok(self)
    }

    /// Drive the remote session catalog from `clock` instead of the wall clock (HS2-4B0KSD
    /// transition tests). Call after [`Self::with_remote_auth`].
    #[must_use]
    pub fn with_remote_auth_clock(mut self, clock: remote_auth::Clock) -> Self {
        self.remote_auth = self.remote_auth.take().map(|auth| auth.with_clock(clock));
        self
    }

    /// Drive GitHub device-flow expiry from `clock` instead of the wall clock (HS2-NNWG8H
    /// transition tests). Call before any flow starts: it replaces the session registry.
    #[must_use]
    pub fn with_github_auth_clock(mut self, clock: remote_auth::Clock) -> Self {
        self.github_auth_sessions = Arc::new(github_auth_sessions::GitHubAuthSessions::new(clock));
        self
    }

    /// Read this server's mTLS material from `dir` instead of the primary store's
    /// `${HOTSHEET_HOME}/tls/<project-id>` (HS2-MSXYJN tests).
    #[must_use]
    pub fn with_tls_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.tls_dir = Some(dir.into());
        self
    }

    /// The mTLS material this server serves with (HS2-MSXYJN).
    pub(crate) fn tls_paths(&self) -> hotsheet_tls::Paths {
        match &self.tls_dir {
            Some(dir) => hotsheet_tls::Paths::at(dir),
            None => hotsheet_tls::Paths::for_store(self.store.root()),
        }
    }

    /// The remote session catalog, when remote authentication is configured.
    pub fn remote_auth(&self) -> Option<&remote_auth::RemoteAuth> {
        self.remote_auth.as_ref()
    }

    /// Change the failure budget of the renewal-token route (tests shorten the window).
    pub fn with_token_failure_budget(mut self, budget: u32, window: std::time::Duration) -> Self {
        self.token_failures = Arc::new(token_throttle::FailureBudget::new(budget, window));
        self
    }

    /// Register the validated desktop or standalone resource tree on the shared supervisor.
    pub fn register_bundled_ticket_sources(&self, root: &std::path::Path) -> Result<(), String> {
        self.code_plugins.register_bundle(root)
    }

    /// HS2-FDNC72: register the packaged `ai-drive` plugin in `root` (a desktop or
    /// standalone `ai-drives` tree) on the shared supervisor. Driven `claude-channel` turns
    /// route through it only while it matches a machine approval.
    pub fn register_bundled_ai_drive(&self, root: &std::path::Path) -> Result<(), String> {
        self.code_plugins.register_ai_drive_bundle(root)
    }

    /// The packaged `ai-drive` route for this server's driven turns, if one is registered
    /// (HS2-FDNC72).
    pub fn ai_drive_route(&self) -> Option<hotsheet_aitools::ai_drive_plugin::AiDriveRoute> {
        self.code_plugins.ai_drive_route()
    }

    /// HS2-4JVJEV: register the packaged `notifiers` plugin in `root` (a desktop or
    /// standalone `notifiers` tree) on the shared supervisor. Built-in notifiers deliver
    /// through it only while it matches a machine approval.
    pub fn register_bundled_notifiers(&self, root: &std::path::Path) -> Result<(), String> {
        self.code_plugins.register_notifier_bundle(root)
    }

    /// The packaged `notifiers` route for this server's deliveries, if one is registered
    /// (HS2-4JVJEV).
    pub fn notifier_route(&self) -> Option<hotsheet_notify::notifier_plugin::NotifierRoute> {
        self.code_plugins.notifier_route()
    }

    /// HS2-EPAEFN: register the packaged `claim-backends` bridge in `root` (a desktop or
    /// standalone `claim-backends` tree) on the shared supervisor, as the route of every
    /// external claim backend built for this server's machine home. An operation runs
    /// through it only while it matches a machine approval.
    pub fn register_bundled_claim_backends(&self, root: &std::path::Path) -> Result<(), String> {
        self.code_plugins
            .register_claim_backend_bundle(root, self.machine_home())
    }

    /// The packaged `claim-backends` route, if one is registered (HS2-EPAEFN).
    pub fn claim_backend_route(
        &self,
    ) -> Option<hotsheet_resource_claims::external::ClaimBackendRoute> {
        self.code_plugins.claim_backend_route()
    }

    /// Stop supervised code-bearing processes and refuse any new launches.
    pub fn stop_code_plugins(&self) {
        self.code_plugins.host().shutdown_all();
    }

    /// A direct remote listener accepts the machine bearer only from an accepted loopback peer.
    pub fn with_remote_listener(mut self) -> Self {
        self.remote_listener = true;
        self
    }

    /// Replace the real-time channels, for example with a short heartbeat in tests.
    #[must_use]
    pub fn with_realtime(mut self, realtime: realtime::Realtime) -> Self {
        self.realtime = std::sync::Arc::new(realtime);
        let mirror = std::sync::Arc::clone(&self.realtime);
        self.event_log.with_lock(|log| log.mirror = Some(mirror));
        self
    }

    pub(crate) fn local_bearer_allowed(&self, peer: Option<std::net::SocketAddr>) -> bool {
        !self.remote_listener || peer.is_some_and(|address| address.ip().is_loopback())
    }

    /// Explicit remote ports for isolated credential/transport tests (HS2-1Y45MZ).
    pub fn with_remote_runtime(mut self, runtime: hotsheet_remotes::RemoteRuntime) -> Self {
        self.remote_runtime = Some(Arc::new(runtime));
        self
    }

    /// Explicit target ports for hermetic synthetic compositions (HS2-4J6V46).
    pub fn with_orchestration_runtime(
        mut self,
        runtime: hotsheet_orchestration::OrchestrationRuntime,
    ) -> Self {
        // HS2-7QHWHJ: an injected runtime still follows this server's ticket changes.
        let events = routes::orchestration::target_events(&self);
        self.orchestration_runtime = Some(Arc::new(runtime.with_target_events(events)));
        self
    }

    /// Opt in to durable Jira field-edit admission. The database belongs in the machine
    /// home, outside both the Git ticket store and its disposable search index.
    pub fn with_jira_outbox(
        mut self,
        path: impl AsRef<FsPath>,
        max_pending: usize,
    ) -> Result<Self, OutboxError> {
        self.jira_outbox = Some(Arc::new(Mutex::new(ProviderOutbox::open(
            path,
            max_pending,
        )?)));
        Ok(self)
    }

    pub fn with_advisory_claim_ledger(
        mut self,
        path: impl AsRef<FsPath>,
    ) -> Result<Self, hotsheet_ticketing::advisory_claim_ledger::ClaimLedgerError> {
        self.advisory_claim_ledger = Some(Arc::new(Mutex::new(AdvisoryClaimLedger::open(path)?)));
        Ok(self)
    }

    /// Root the machine-local cache (browser/ffmpeg video posters) at `dir` instead of
    /// `${HOTSHEET_CACHE_DIR}` / the platform cache dir, so tests never mutate the
    /// process environment (HS2-FQEESP).
    pub fn with_cache_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.cache_dir = Arc::new(dir.into());
        self
    }

    /// The machine-local cache root this state writes video posters under.
    pub fn cache_dir(&self) -> &std::path::Path {
        &self.cache_dir
    }

    /// The machine-local home this state reads and writes under.
    pub fn machine_home(&self) -> &std::path::Path {
        &self.machine_home
    }

    /// Native account selection and observation share the same machine-local registry and defaults.
    pub(crate) fn native_auth_profile_registry(
        &self,
    ) -> hotsheet_ticketing::provider_auth_profiles::NativeAuthProfileRegistry {
        hotsheet_ticketing::provider_auth_profiles::NativeAuthProfileRegistry::new(
            self.machine_home(),
            hotsheet_plugins::native_auth_profile::effective_defaults(),
        )
    }

    /// The followers of reported CI runs (HS2-CC7TCB).
    pub fn ci_follow(&self) -> &ci_follow::CiFollow {
        &self.ci_follow
    }

    /// Follow reported GitHub Actions runs with `follow`: an explicit Job monitor and
    /// token check, for tests against a loopback provider (HS2-CC7TCB).
    pub fn with_ci_follow(mut self, follow: ci_follow::CiFollow) -> Self {
        self.ci_follow = follow;
        self
    }

    /// This machine's provider configuration (HS2-7QPJ05): the one registry
    /// `<machine home>/providers.json` that every store on the machine and every
    /// `hotsheet-cli` share. Each call first merges any pending legacy copy, including the
    /// primary store's HS2-1M8E9D per-store file or store-root file. A failed migration is
    /// logged; the registry still names the machine file, never a store file.
    pub fn provider_config(&self) -> ProviderConfigRegistry {
        let key = self
            .primary_instance_id
            .clone()
            .unwrap_or_else(|_| hotsheet_ticketing::git_connection_id(&self.store));
        match hotsheet_ticketing::migrate_machine_provider_config(
            &self.machine_home,
            Some(hotsheet_ticketing::ProviderMigrationStore {
                key: &key,
                root: self.store.root(),
            }),
        ) {
            Ok(report) => {
                for warning in report.warnings {
                    tracing::warn!(%warning, "providers: configuration migration");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "providers: could not migrate this machine's configuration");
            }
        }
        ProviderConfigRegistry::for_machine(&self.machine_home)
    }

    /// The instance-file / index-writer-lock registry under [`Self::machine_home`].
    pub fn instance_registry(&self) -> lifecycle::InstanceRegistry {
        lifecycle::InstanceRegistry::at(self.machine_home.join("instances"))
    }

    fn key_registry(&self) -> KeyRegistry<CachedSecretStore<OsKeychain>> {
        KeyRegistry::new(
            self.machine_home.as_ref().clone(),
            self.managed_secrets
                .store(self.machine_home.as_ref().clone(), OsKeychain),
        )
    }

    fn read_installed_source<T>(
        &self,
        checkout_id: &str,
        connection_id: &str,
        read: impl FnOnce(
            &hotsheet_plugin_host::RuntimeTicketProvider,
        ) -> Result<T, hotsheet_ticketing::ProviderError>,
    ) -> Result<T, hotsheet_ticketing::ProviderError> {
        let providers = self.provider_config();
        let keys = self.key_registry();
        hotsheet_extsync::InstalledTicketSources::new(
            self.machine_home(),
            &providers,
            &self.checkout_registry,
            &keys,
            "hotsheet-server",
            env!("CARGO_PKG_VERSION"),
        )
        // HS2-GGZB37: the server's lifetime supervisor serves attached package revisions.
        .with_shared_host(Arc::clone(self.code_plugins.host()))
        .read(checkout_id, connection_id, read)
    }

    /// HS2-GGZB37: end the supervised processes of installed revisions no connection pins
    /// any more. Checkout reads call it first, so a detach takes effect at the next read
    /// even when the detached source is no longer linked.
    pub(crate) fn retire_detached_installed_sources(&self) {
        let providers = self.provider_config();
        let keys = self.key_registry();
        let retired = hotsheet_extsync::InstalledTicketSources::new(
            self.machine_home(),
            &providers,
            &self.checkout_registry,
            &keys,
            "hotsheet-server",
            env!("CARGO_PKG_VERSION"),
        )
        .with_shared_host(Arc::clone(self.code_plugins.host()))
        .retire_detached();
        if let Err(error) = retired {
            tracing::warn!(%error, "plugins: could not check detached installed sources");
        }
    }

    /// Override checkout-registry storage (primarily for hermetic tests).
    pub fn with_checkout_registry(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.checkout_registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(path);
        self
    }

    pub fn with_commands(
        mut self,
        definitions: Vec<hotsheet_ticketing::commands::CommandDefinition>,
    ) -> Self {
        self.commands = commands::CommandManager::new(self.store.root().to_path_buf(), definitions);
        self
    }

    pub fn with_tts_providers(mut self, providers: Vec<Arc<dyn tts::TtsProvider>>) -> Self {
        self.tts = tts::TtsProviders::new(providers);
        self
    }

    /// Inject the client-drive adapter (hermetic server/API tests).
    pub fn with_client_drive_backend(
        mut self,
        backend: Arc<dyn client_drive::ClientDriveBackend>,
    ) -> Self {
        self.client_drives = client_drive::ClientDriveManager::new(backend);
        self
    }

    pub fn with_client_drive_persistence(
        mut self,
        session_path: std::path::PathBuf,
        home_root: std::path::PathBuf,
    ) -> Result<Self, client_drive::ClientDriveError> {
        self.client_drives = client_drive::ClientDriveManager::with_persistence(
            Arc::new(client_drive::NativeClientDriveBackend),
            session_path,
            home_root,
        )?;
        Ok(self)
    }

    /// Inject a hermetic backend while retaining the real durable session catalog.
    pub fn with_client_drive_backend_persistence(
        mut self,
        backend: Arc<dyn client_drive::ClientDriveBackend>,
        session_path: std::path::PathBuf,
        home_root: std::path::PathBuf,
    ) -> Result<Self, client_drive::ClientDriveError> {
        self.client_drives =
            client_drive::ClientDriveManager::with_persistence(backend, session_path, home_root)?;
        Ok(self)
    }

    /// Name who launched this server (`cli`, `dev-bridge`, `stable-dev`,
    /// `local-host-snapshot`, or any explicit label). Reported by `/health`,
    /// `/compatibility`, and every instance registration published afterwards (HS2-GWFEAA).
    pub fn set_launcher(&self, launcher: impl Into<String>) {
        let mut current = self.launcher.lock_or_recover();
        *current = launcher.into();
    }

    /// HS2-QPJQ7A: record the remote listener's URL beside the local URL clients use.
    pub fn set_remote_listener_url(&self, url: String) {
        *self.remote_listener_url.lock_or_recover() = Some(url);
    }

    /// The remote listener's URL when this server also serves a local listener.
    pub fn remote_listener_url(&self) -> Option<String> {
        self.remote_listener_url.lock_or_recover().clone()
    }

    /// The launcher label this server reports (HS2-GWFEAA).
    pub fn launcher(&self) -> String {
        self.launcher.lock_or_recover().clone()
    }

    /// The executable this server process started from, when the OS can tell (HS2-GWFEAA).
    pub fn executable(&self) -> Option<String> {
        std::env::current_exe()
            .ok()
            .map(|path| path.display().to_string())
    }

    /// Override local-build source monitoring (primarily for embedders and tests).
    pub fn with_source_revision_monitor(
        mut self,
        monitor: source_revision::SourceRevisionMonitor,
    ) -> Self {
        self.source_revision = monitor;
        self
    }

    /// Register an injected provider (deterministic tests and embedders). Production
    /// connections normally load from `providers.json` and the key registry.
    pub fn with_ticket_provider(
        self,
        provider: Arc<dyn hotsheet_ticketing::TicketProvider>,
    ) -> Self {
        self.injected_providers
            .register(provider)
            .expect("fresh injected provider registry");
        self
    }

    /// The shared driving-loop connection registry — the loop registers each ticket it
    /// drives, and `GET /connections` reads it (HS2-TCV3BF).
    pub fn drive_registry(&self) -> Arc<Mutex<hotsheet_aitools::ConnectionRegistry>> {
        self.drive_registry.clone()
    }

    /// Subscribe to the live change/announce bus (what the real-time channels mirror).
    pub fn subscribe(&self) -> broadcast::Receiver<ChangeEvent> {
        self.events.subscribe()
    }

    /// Seed the permission bridge with the durable `Always` allow-rules stored at `path`,
    /// and persist future `Always` answers there. This synchronous builder remains
    /// for tests and embedders; the server binary uses deferred loading so Keychain
    /// cannot delay HTTP binding (HS2-Q7R2RM).
    pub fn with_permission_rules(self, path: impl Into<std::path::PathBuf>) -> Self {
        let path = path.into();
        self.register_permission_rule_path(&path);
        let key = match hotsheet_aitools::permission_action_key_for(&path) {
            Ok(key) => key,
            Err(error) => {
                tracing::warn!(%error, "permission action key unavailable; durable rules disabled");
                self.permissions.drop_durable_rules();
                return self;
            }
        };
        self.permissions
            .reseed_rules_with_key(key, self.legacy_permission_rules(&path));
        self
    }

    /// Configure the legacy vault without touching Keychain. Production calls this
    /// before binding, then starts the loader after the listener exists. Durable
    /// auto-answers and writes fail closed until the loader succeeds (HS2-Q7R2RM).
    pub fn with_permission_rules_deferred(self, path: impl Into<std::path::PathBuf>) -> Self {
        let path = path.into();
        self.register_permission_rule_path(&path);
        self.permissions.drop_durable_rules();
        self.permission_rules_loading.store(true, Ordering::Release);
        self
    }

    fn register_permission_rule_path(&self, path: &std::path::Path) {
        let project = self.store.root().display().to_string();
        {
            let mut paths = self.permission_rule_paths.lock_or_recover();
            paths.insert(String::new(), path.to_path_buf());
            paths.insert(project, path.to_path_buf());
        }
        let validation_paths = self.permission_rule_paths.clone();
        self.permissions.set_durable_validator(move |project| {
            validation_paths
                .lock_or_recover()
                .get(project)
                .is_some_and(|path| {
                    path.is_file() && hotsheet_aitools::permission_rules_health(path).is_ok()
                })
        });
    }

    fn legacy_permission_rules(
        &self,
        path: &std::path::Path,
    ) -> Vec<hotsheet_aitools::PermissionRule> {
        let project = self.store.root().display().to_string();
        let stored_rules = hotsheet_aitools::load_permission_rules(path);
        let mut rules = stored_rules
            .clone()
            .into_iter()
            .map(|mut rule| {
                rule.project.clear();
                rule
            })
            .collect::<Vec<_>>();
        rules.extend(stored_rules.into_iter().map(|mut rule| {
            rule.project = project.clone();
            rule
        }));
        rules
    }

    /// Begin OS credential lookup without blocking startup or HTTP serving.
    /// A failed read leaves legacy durable rules locked; Settings can retry later.
    pub fn spawn_permission_rules_load(&self) -> std::thread::JoinHandle<()> {
        self.spawn_permission_rules_load_with(hotsheet_aitools::load_permission_rules_with_key)
    }

    fn spawn_permission_rules_load_with<F>(&self, load: F) -> std::thread::JoinHandle<()>
    where
        F: Fn(
                &std::path::Path,
            ) -> std::io::Result<([u8; 32], Vec<hotsheet_aitools::PermissionRule>)>
            + Send
            + 'static,
    {
        let paths = self.permission_rule_paths.lock_or_recover().clone();
        let path = paths
            .get("")
            .cloned()
            .expect("deferred permission rules path configured");
        let project = self.store.root().display().to_string();
        let extra_paths = paths
            .into_iter()
            .filter(|(name, _)| {
                !name.is_empty() && name != &project && !name.starts_with("checkout:")
            })
            .collect::<Vec<_>>();
        let state = self.clone();
        std::thread::spawn(move || {
            match state.credential_access.observe(|| load(&path)) {
                Ok((key, stored)) => {
                    let mut rules = stored.clone();
                    for rule in &mut rules {
                        rule.project.clear();
                    }
                    rules.extend(stored.into_iter().map(|mut rule| {
                        rule.project = project.clone();
                        rule
                    }));
                    state.permissions.restore_durable_rules_with_key(key, rules);
                    routes::terminals::emit_permission_rules_changed(&state, &project);
                }
                Err(error) => {
                    tracing::warn!(%error, "permission action key unavailable; durable rules disabled")
                }
            }
            for (project, path) in extra_paths {
                match state.credential_access.observe(|| load(&path)) {
                    Ok((key, rules)) => {
                        let rules = rules
                            .into_iter()
                            .map(|mut rule| {
                                rule.project = project.clone();
                                rule
                            })
                            .collect();
                        state.permissions.add_project_rules(&project, key, rules);
                        routes::terminals::emit_permission_rules_changed(&state, &project);
                    }
                    Err(error) => {
                        tracing::warn!(%project, %error, "configured permission vault unavailable")
                    }
                }
            }
            state
                .permission_rules_loading
                .store(false, Ordering::Release);
        })
    }

    /// The shared permission bridge — the drive/tool side blocks on it via
    /// `request_blocking`; the server answers it over `POST /permissions/{id}`.
    pub fn permission_bridge(&self) -> Arc<hotsheet_aitools::SharedPermissionBridge> {
        self.permissions.clone()
    }

    /// Record every journaled human-feedback delivery of the hosted stores (HS2-5TE2TG); run
    /// once after startup hosting. Returns how many stores had journaled deliveries.
    pub fn reconcile_feedback_deliveries(&self) -> usize {
        crate::routes::feedback_session::reconcile_hosted_deliveries(self)
    }

    /// The `(url-id, root-path)` of every hosted store — the set the background sync loop
    /// iterates (sync, Trash purge, distributed work), sorted by id. Read from the store
    /// registry alone: the loops open each store themselves, so parsing every ticket just
    /// to enumerate roots was wasted work on every pass (HS2-4XXRJP).
    pub fn hosted_store_roots(&self) -> Vec<(String, String)> {
        let mut roots: Vec<(String, String)> = self
            .host
            .locations()
            .into_iter()
            .map(|(id, root)| (id, root.display().to_string()))
            .collect();
        roots.sort_by(|a, b| a.0.cmp(&b.0));
        roots
    }

    /// The root of every checkout linked to a hosted Git store, sorted and without
    /// duplicates: the code checkouts whose group registries the sync loop publishes and
    /// refreshes (HS2-9EGWC4).
    pub fn group_registry_checkout_roots(&self) -> Vec<String> {
        let canonical = |path: &FsPath| {
            hotsheet_sync::paths::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        };
        let hosted: Vec<std::path::PathBuf> = self
            .hosted_store_roots()
            .into_iter()
            .map(|(_, root)| canonical(FsPath::new(&root)))
            .collect();
        let mut roots: Vec<String> = self
            .checkout_registry
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter(|checkout| {
                checkout.sources.iter().any(|source| {
                    source.is_native_store()
                        && hosted.contains(&canonical(FsPath::new(&source.locator)))
                })
            })
            .map(|checkout| checkout.root)
            .collect();
        roots.sort();
        roots.dedup();
        roots
    }

    /// Effective automatic Trash retention for a hosted store. A store may be shared by
    /// several checkouts; the longest configured retention wins so one project cannot
    /// permanently remove another project's recoverable tickets early.
    fn trash_cleanup_days_for_store(&self, root: &FsPath) -> u32 {
        let canonical_root =
            hotsheet_sync::paths::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let mut configured = None;
        for checkout in self.checkout_registry.list().unwrap_or_default() {
            let linked = checkout.sources.iter().any(|source| {
                source.is_native_store()
                    && hotsheet_sync::paths::canonicalize(FsPath::new(&source.locator))
                        .unwrap_or_else(|_| source.locator.clone().into())
                        == canonical_root
            });
            if !linked {
                continue;
            }
            match checkout.settings().trash_cleanup_days() {
                Ok(days) => {
                    configured = Some(configured.map_or(days, |current: u32| current.max(days)))
                }
                Err(error) => tracing::warn!(
                    checkout = %checkout.id,
                    %error,
                    "trash retention setting ignored"
                ),
            }
        }
        configured.unwrap_or(hotsheet_ticketing::DEFAULT_TRASH_CLEANUP_DAYS)
    }

    /// Every external provider connection a registered checkout links, with the longest
    /// `trash_cleanup_days` among those checkouts, so a sweep never purges a provider's
    /// Trash early on behalf of another project (GH-5).
    fn provider_trash_retention(&self) -> std::collections::BTreeMap<String, u32> {
        let mut retention = std::collections::BTreeMap::new();
        for checkout in self.checkout_registry.list().unwrap_or_default() {
            let days = checkout
                .settings()
                .trash_cleanup_days()
                .unwrap_or(hotsheet_ticketing::DEFAULT_TRASH_CLEANUP_DAYS);
            for source in checkout
                .sources
                .iter()
                .filter(|source| source.is_external_provider())
            {
                retention
                    .entry(source.connection_id.clone())
                    .and_modify(|current: &mut u32| *current = (*current).max(days))
                    .or_insert(days);
            }
        }
        retention
    }

    /// The canonical root of every Git ticket store linked to a registered checkout,
    /// sorted and without duplicates (HS2-D9ZGAE). Read from the checkout registry alone,
    /// so it includes stores no client has opened since the host started. A source whose
    /// directory no longer exists is left out.
    pub fn registered_git_store_roots(&self) -> Vec<std::path::PathBuf> {
        let mut roots: Vec<std::path::PathBuf> = self
            .checkout_registry
            .list()
            .unwrap_or_default()
            .into_iter()
            .flat_map(|checkout| checkout.sources)
            .filter(|source| source.is_native_store())
            .filter_map(|source| {
                hotsheet_sync::paths::canonicalize(FsPath::new(&source.locator)).ok()
            })
            .filter(|root| root.is_dir())
            .collect();
        roots.sort();
        roots.dedup();
        roots
    }

    /// Ask the background sync loop for one prompt sync of the store at `root`
    /// (HS2-D9ZGAE, `POST /sync/kick`). Only a store this host already syncs is accepted:
    /// a hosted store or a Git store linked to a registered checkout. The loop coalesces
    /// the request with other kicks and with its regular pass, and while it is backed off
    /// for an offline remote the request waits for that pass rather than adding one.
    pub fn request_store_sync(&self, root: &FsPath) -> sync_loop::StoreSyncRequest {
        let Ok(root) = hotsheet_sync::paths::canonicalize(root) else {
            return sync_loop::StoreSyncRequest::NotRegistered;
        };
        let hosted = self.hosted_store_roots().into_iter().any(|(_, hosted)| {
            hotsheet_sync::paths::canonicalize(FsPath::new(&hosted))
                .ok()
                .as_ref()
                == Some(&root)
        });
        if !hosted && !self.registered_git_store_roots().contains(&root) {
            return sync_loop::StoreSyncRequest::NotRegistered;
        }
        let kicker = self.sync_kick.lock_or_recover();
        match kicker.as_ref() {
            Some(tx) if tx.send(sync_loop::SyncKick::Store(root)).is_ok() => {
                sync_loop::StoreSyncRequest::Accepted
            }
            _ => sync_loop::StoreSyncRequest::NotRunning,
        }
    }

    /// Register the background sync loop's kick channel (called by [`sync_loop::spawn_sync_loop`]).
    pub fn set_sync_kicker(&self, tx: std::sync::mpsc::Sender<sync_loop::SyncKick>) {
        {
            let mut k = self.sync_kick.lock_or_recover();
            *k = Some(tx);
        }
    }

    /// Nudge the sync loop to run now (best-effort; a no-op if the loop isn't running).
    fn kick_sync(&self) {
        {
            let k = self.sync_kick.lock_or_recover();
            if let Some(tx) = k.as_ref() {
                let _ = tx.send(sync_loop::SyncKick::All);
            }
        }
    }

    /// Persist the indexes of `POST /stores`-registered stores to
    /// `${HOTSHEET_HOME}/index/` (call this in a real server run; leave off in tests so
    /// they never write under the machine home). Builder-style.
    pub fn with_persistent_registered_indexes(mut self) -> Self {
        self.persist_indexes = true;
        self
    }

    /// Enable the **detached terminal broker** (HS2-ERT00F): terminals live in a separate
    /// `hotsheet-terminal-broker` process (spawned/discovered for the primary store), so they
    /// survive a server restart. Opt-in — without it, terminals are in-process.
    pub fn with_terminal_broker(mut self) -> anyhow::Result<Self> {
        self.terminal_broker = Some(terminal_broker::TerminalBroker::ensure(self.store.root())?);
        Ok(self)
    }

    /// Point terminal ops at an explicit already-running broker (tests).
    pub fn with_terminal_broker_at(mut self, broker: terminal_broker::TerminalBroker) -> Self {
        self.terminal_broker = Some(broker);
        self
    }

    /// Run `tool`'s hook-reported session-push adapter through `program` instead of its
    /// launch program on `PATH` (hermetic tests use a fake `codex`; HS2-FKM97G).
    pub fn with_session_push_program(mut self, tool: &str, program: std::path::PathBuf) -> Self {
        Arc::make_mut(&mut self.session_push_programs).insert(tool.to_string(), program);
        self
    }

    /// Treat `home` as the `CODEX_HOME` of Codex sessions that report none, so the Codex
    /// rollout watch never reads the user's real sessions from a hermetic test (HS2-CYHAWB).
    pub fn with_default_codex_home(mut self, home: std::path::PathBuf) -> Self {
        self.default_codex_home = Some(Arc::new(home));
        self
    }

    /// Derive the screen saver's snapshot locations from `home` instead of the process
    /// environment, so concurrent test servers never overwrite one another's snapshot
    /// in the one folder `.cargo/config.toml` forces for every process (HS2-MC2PSC).
    pub fn with_screensaver_home(mut self, home: std::path::PathBuf) -> Self {
        self.screensaver_home = Some(Arc::new(home));
        self
    }

    /// HS2-VZ194K: the count of screen saver snapshot writes this server finished, which
    /// changes after each one. macOS delivers a file event through `fseventsd`, which under
    /// heavy file churn starts a stream or reports a write tens of seconds late; a reader
    /// that must see one write waits here instead.
    pub fn screensaver_writes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.screensaver_writes.subscribe()
    }

    pub(crate) fn note_screensaver_write(&self) {
        self.screensaver_writes.send_modify(|count| *count += 1);
    }

    pub(crate) fn screensaver_locations(
        &self,
    ) -> Option<hotsheet_ticketing::screensaver::Locations> {
        match &self.screensaver_home {
            Some(home) => Some(hotsheet_ticketing::screensaver::Locations::for_home(
                home.as_ref().clone(),
            )),
            None => hotsheet_ticketing::screensaver::locations_from_env(),
        }
    }

    pub(crate) fn default_codex_home(&self) -> std::path::PathBuf {
        self.default_codex_home
            .as_deref()
            .cloned()
            .unwrap_or_else(hotsheet_sync::env_path::default_codex_home)
    }

    /// Observe a project open's background setup refresh and worklist regeneration
    /// (hermetic tests; HS2-DRWSTR). The hook runs on the background thread doing the work,
    /// so a test may block in it to hold that work while it proves the open already
    /// responded, instead of bounding the open by wall-clock time.
    pub fn with_open_background_hook(
        mut self,
        hook: impl Fn(OpenBackgroundWork) + Send + Sync + 'static,
    ) -> Self {
        self.open_background_hook = Some(Arc::new(hook));
        self
    }

    /// The open-background observer alone, so background work need not hold all of state.
    pub(crate) fn open_background_observer(&self) -> OpenBackgroundObserver {
        OpenBackgroundObserver(self.open_background_hook.clone())
    }

    /// The plugin search roots this server discovers and starts tools from.
    pub fn plugin_dirs(&self) -> Vec<std::path::PathBuf> {
        self.plugin_dirs.to_vec()
    }

    /// Override plugin search roots (for hermetic hosts and integration tests).
    pub fn with_plugin_dirs(mut self, dirs: Vec<std::path::PathBuf>) -> Self {
        self.plugin_dirs = Arc::new(dirs);
        self.model_catalogs = Arc::default();
        self
    }

    /// Replace AI-tool discovery's memo lifetime and scan (hermetic tests; HS2-BK350W).
    /// The scan receives the plugin search dirs, model catalogs, and the refresh flag,
    /// exactly like the production [`hotsheet_aitools::discover_ai_tool_descriptors`].
    /// Resets the memo.
    pub fn with_ai_tool_discovery<F>(mut self, ttl: std::time::Duration, scanner: F) -> Self
    where
        F: Fn(
                &[std::path::PathBuf],
                &mut hotsheet_aitools::ModelCatalogCache,
                bool,
            ) -> Vec<hotsheet_plugins::AiToolDescriptor>
            + Send
            + Sync
            + 'static,
    {
        self.ai_tool_discovery = Arc::new(ai_tool_discovery::AiToolDiscoveryConfig {
            ttl,
            scanner: Arc::new(scanner),
        });
        self.model_catalogs = Arc::default();
        self
    }

    /// Follow Claude transcripts on `stream` instead of the platform's file events
    /// (HS2-1Z17A4), so a test reports each append itself instead of waiting on a
    /// backlogged `fseventsd`. Applies to follows started after this call.
    #[must_use]
    pub fn with_transcript_stream(mut self, stream: hotsheet_jobs::watch::InProcessStream) -> Self {
        self.transcript_stream = Some(stream);
        self
    }

    /// Replace only the discovery memo lifetime, keeping the real scan (tests that
    /// exercise real tool discovery but must not see the memo expire mid-test when that
    /// scan is slow; HS2-BK350W). Resets the memo.
    pub fn with_ai_tool_discovery_ttl(mut self, ttl: std::time::Duration) -> Self {
        let scanner = self.ai_tool_discovery.scanner.clone();
        self.ai_tool_discovery =
            Arc::new(ai_tool_discovery::AiToolDiscoveryConfig { ttl, scanner });
        self.model_catalogs = Arc::default();
        self
    }

    /// Warm the AI model catalog in the background at server start so the **first** client
    /// doesn't pay cold discovery on its startup path (HS2-MYDN7C follow-up to HS2-10R4VV).
    /// Discovery is blocking subprocess work, so it runs on a detached thread
    /// (`discovered_ai_tools_off_runtime`) that never delays binding, serving, or a stop
    /// (HS2-NPBZJ9); a failure just
    /// leaves the cache cold for the first on-demand discovery to fill. Call once, after the
    /// runtime is up and this process has decided it is the serving instance.
    pub fn prewarm_ai_catalog(&self) {
        let state = self.clone();
        tokio::spawn(async move {
            // Best-effort warm-up: a failure leaves the cache cold for on-demand discovery.
            let _ = discovered_ai_tools_off_runtime(&state, false).await;
        });
    }

    /// Set the URL injected into interactively launched tools. The real server calls this
    /// after binding; tests may use it without publishing machine discovery files.
    pub fn set_terminal_server_url(&self, url: String) {
        {
            let mut slot = self.terminal_server_url.lock_or_recover();
            *slot = Some(url);
        }
    }

    /// State over a store with a fresh **in-memory** index rebuilt from it (tests, or
    /// a run that doesn't want to persist the cache).
    pub fn new(store: FsStore, secret: String) -> anyhow::Result<Self> {
        store.metadata()?;
        let index = Index::open_in_memory(store.root().display().to_string())?;
        index.rebuild_from_store(&store)?;
        Ok(Self::with_index(store, secret, index))
    }

    /// The default (primary) served store as a host entry — what the unprefixed routes
    /// operate on.
    fn default_entry(&self) -> StoreEntry {
        StoreEntry {
            instance_id: self.primary_instance_id.as_ref().ok().cloned(),
            store: self.store.clone(),
            index: self.index.clone(),
            corrupt: self.corrupt.clone(),
            claims: self.claims.clone(),
            freshness: self.freshness.clone(),
        }
    }

    fn require_primary_store_identity(&self) -> Result<(), ApiError> {
        let expected = self.primary_instance_id.as_ref().map_err(|error| {
            ApiError::new(
                StatusCode::CONFLICT,
                format!("primary ticket store identity was unavailable at startup: {error}"),
            )
        })?;
        let current = self.store.metadata().map_err(|error| {
            ApiError::new(
                StatusCode::CONFLICT,
                format!("primary ticket store cannot be verified: {error}"),
            )
        })?;
        if current.instance_id.as_ref() != Some(expected) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "primary ticket store has a different identity at its startup path; restore the original store or restart the server to select the replacement",
            ));
        }
        Ok(())
    }
}
/// Build the router. Ticket routes require the secret; `/health` and the real-time channels
/// don't (a channel checks the secret via a query param, since browsers can't set WS headers).
pub fn app(state: AppState) -> Router {
    // HS2-VPZGJK: a Git store bound to an external or Upstash backend claims through it.
    hotsheet_resource_claims::store_claims::install();
    let protected = Router::new()
        .route("/checkouts/{reference}/jobs", get(routes::jobs::list_jobs))
        .route(
            "/checkouts/{reference}/jobs/report",
            post(routes::jobs::report_job),
        )
        .route(
            "/checkouts/{reference}/jobs/{id}",
            get(routes::jobs::get_job),
        )
        .route(
            "/checkouts/{reference}/jobs/{id}/feed",
            get(routes::jobs::get_job_feed),
        )
        .route(
            "/checkouts/{reference}/jobs/{id}/cancel",
            post(routes::jobs::cancel_job),
        )
        .route(
            "/checkouts/{reference}/jobs/{id}/stop-watching",
            post(routes::jobs::stop_watching_job),
        )
        .route(
            "/checkouts/{reference}/jobs/{id}/dismiss",
            post(routes::jobs::dismiss_job),
        )
        .route("/tickets", get(list_tickets).post(create_ticket))
        .route("/tickets/{id}", get(get_ticket).patch(update_ticket))
        .route("/tickets/{id}/note-doctor", get(get_ticket_note_doctor))
        .route("/note-doctor", get(get_note_doctor_sweep))
        .route("/tickets/{id}/notes/{note_id}", delete(delete_ticket_note))
        .route(
            "/tickets/{id}/attachments",
            post(add_ticket_attachment).layer(DefaultBodyLimit::max(MAX_ATTACHMENT_BODY_BYTES)),
        )
        .route(
            "/tickets/{id}/attachments/{attachment_id}",
            axum::routing::put(update_ticket_attachment_annotations),
        )
        .route("/tickets/{id}/close", post(close_ticket))
        .route("/tickets/{id}/assign", post(assign_ticket))
        // Coordination: claim next or one exact ticket, release, renew a lease.
        .route("/claim-next", post(claim_next_ticket))
        .route("/tickets/{id}/claim", post(claim_ticket))
        .route("/tickets/{id}/release", post(release_ticket))
        .route("/tickets/{id}/renew", post(renew_ticket))
        // HS2-0M383C: an MCP worker reads its claims lost after a sync, once.
        .route("/claim-conflicts", post(take_claim_conflicts))
        // Cross-store copy / move (HS2-60 / HS2-S4H2AM): source is the default store,
        // `?to=<store_id>` names a hosted destination store.
        .route("/tickets/{id}/copy", post(copy_ticket_route))
        .route("/tickets/{id}/move", post(move_ticket_route))
        .route("/batch", post(batch_update))
        // Ticket groups (HS2-PDSHNN, HS2-8CDFKR, HS2-9KZSD4): default store, one hosted
        // store, one provider connection, and the project-wide checkout namespace, which
        // alone has a group registry (create, rename, migrate).
        .route("/groups", get(routes::groups::list_groups))
        .route("/groups/rename", post(routes::groups::rename_group))
        .route("/groups/ungroup", post(routes::groups::ungroup))
        .route("/groups/merge", post(routes::groups::merge_groups))
        .route(
            "/stores/{store_id}/groups",
            get(routes::groups::list_store_groups),
        )
        .route(
            "/stores/{store_id}/groups/rename",
            post(routes::groups::rename_store_group),
        )
        .route(
            "/stores/{store_id}/groups/ungroup",
            post(routes::groups::ungroup_store),
        )
        .route(
            "/stores/{store_id}/groups/merge",
            post(routes::groups::merge_store_groups),
        )
        .route(
            "/providers/{connection_id}/groups",
            get(routes::groups::list_provider_groups),
        )
        .route(
            "/providers/{connection_id}/groups/rename",
            post(routes::groups::rename_provider_group),
        )
        .route(
            "/providers/{connection_id}/groups/ungroup",
            post(routes::groups::ungroup_provider),
        )
        .route(
            "/providers/{connection_id}/groups/merge",
            post(routes::groups::merge_provider_groups),
        )
        .route(
            "/checkouts/{reference}/groups",
            get(routes::groups::list_checkout_groups).post(routes::groups::create_checkout_group),
        )
        .route(
            "/checkouts/{reference}/groups/rename",
            post(routes::groups::rename_checkout_group),
        )
        .route(
            "/checkouts/{reference}/groups/ungroup",
            post(routes::groups::ungroup_checkout),
        )
        .route(
            "/checkouts/{reference}/groups/merge",
            post(routes::groups::merge_checkout_groups),
        )
        .route(
            "/checkouts/{reference}/groups/delete",
            post(routes::groups::delete_checkout_group),
        )
        .route(
            "/checkouts/{reference}/groups/migrate",
            post(routes::groups::migrate_checkout_groups),
        )
        .route(
            "/checkouts/{reference}/milestones",
            get(routes::milestones::list_checkout_milestones)
                .post(routes::milestones::create_checkout_milestone),
        )
        .route(
            "/checkouts/{reference}/milestone-settings",
            get(routes::milestones::checkout_milestone_settings),
        )
        .route(
            "/checkouts/{reference}/milestone-settings/order",
            patch(routes::milestones::patch_checkout_milestone_order),
        )
        .route(
            "/checkouts/{reference}/milestone-settings/{milestone}/pin",
            put(routes::milestones::put_checkout_milestone_pin),
        )
        .route(
            "/checkouts/{reference}/milestones/{milestone}",
            get(routes::milestones::get_checkout_milestone)
                .patch(routes::milestones::edit_checkout_milestone)
                .delete(routes::milestones::delete_checkout_milestone),
        )
        .route(
            "/checkouts/{reference}/milestones/{milestone}/commits",
            get(routes::milestones::get_checkout_milestone_commits),
        )
        .route(
            "/checkouts/{reference}/milestones/{milestone}/close",
            post(routes::milestones::close_checkout_milestone),
        )
        .route(
            "/checkouts/{reference}/milestones/{milestone}/reopen",
            post(routes::milestones::reopen_checkout_milestone),
        )
        .route(
            "/checkouts/{reference}/milestones/{milestone}/move-open",
            post(routes::milestones::move_open_checkout_milestone),
        )
        .route("/setup/{tool}", post(setup_tool))
        // Multi-store (HS2-87): list/register hosted stores + store-scoped ticket routes
        // (path-prefix scheme, maintainer's pick), sharing the default routes' logic.
        .route("/stores", get(list_stores).post(add_store))
        .route("/providers", get(list_providers))
        .route("/plugins", get(routes::code_plugins::list))
        .route("/plugins/{id}/trust", post(routes::code_plugins::trust))
        .route("/plugins/{id}/verify", post(routes::code_plugins::verify))
        .route(
            "/plugins/{id}/reset-circuit",
            post(routes::code_plugins::reset_circuit),
        )
        .route(
            "/providers/{connection_id}/webhook",
            get(github_webhooks::setup_instructions).put(github_webhooks::configure),
        )
        .route("/provider-transfers/copy", post(provider_copy_route))
        .route("/provider-transfers/move", post(provider_move_route))
        .route("/checkouts", get(list_checkouts).post(register_checkout))
        .route("/projects/open", post(open_project))
        .route(
            "/projects/follow-relocation",
            post(follow_project_relocation),
        )
        .route("/checkouts/{reference}/close", post(close_checkout_session))
        .route(
            "/checkouts/{reference}",
            get(resolve_checkout).delete(remove_checkout_route),
        )
        .route("/checkouts/{reference}/workers", get(checkout_workers))
        // HS2-F27PB6: one worker's validated checkout, read-only; the request names no path.
        .route(
            "/checkouts/{reference}/workers/{worker}/git-status",
            get(routes::worker_git_status::worker_git_status),
        )
        .route(
            "/checkouts/{reference}/workers/up-next/{connection_id}",
            get(routes::providers::queue_observation::observe_provider_queue),
        )
        // The latest CI run a local tool observed (HS2-M8HHEA); no inbound exposure.
        .route(
            "/checkouts/{reference}/ci-status",
            post(ci_status::report_ci_status).delete(ci_status::clear_ci_status),
        )
        .route(
            "/checkouts/{reference}/worker-plan",
            axum::routing::put(replace_worker_plan),
        )
        .route(
            "/checkouts/{reference}/worker-plan/events",
            get(worker_plan_events),
        )
        .route(
            "/checkouts/{reference}/worker-plan/dispatch",
            post(dispatch_worker_plan),
        )
        .route(
            "/checkouts/{reference}/integration-strategies",
            get(get_integration_strategies).put(put_integration_strategies),
        )
        // HS2-7J2ZSE: provisional readiness (HS2-2SJPCH) beside the strategies.
        .route(
            "/checkouts/{reference}/speculation/policy",
            get(routes::checkout_workers::get_speculation_policy)
                .put(routes::checkout_workers::put_speculation_policy),
        )
        .route(
            "/checkouts/{reference}/speculation/{operation}",
            get(routes::checkout_workers::get_speculation)
                .post(routes::checkout_workers::post_speculation),
        )
        .route(
            "/checkouts/{reference}/development-strategy",
            get(get_development_strategy).put(put_development_strategy),
        )
        // HS2-15VJSS: send the release train now, beside the strategy that declares it.
        .route(
            "/checkouts/{reference}/release-train/depart",
            post(routes::checkout_workers::post_train_depart),
        )
        .route(
            "/checkouts/{reference}/commands",
            get(list_checkout_commands).put(save_checkout_commands),
        )
        .route(
            "/checkouts/{reference}/command-schedules",
            get(routes::command_schedules::list),
        )
        .route(
            "/checkouts/{reference}/command-schedules/preview",
            post(routes::command_schedules::preview),
        )
        .route(
            "/checkouts/{reference}/command-schedules/{command_id}",
            axum::routing::put(routes::command_schedules::put)
                .delete(routes::command_schedules::delete),
        )
        .route(
            "/checkouts/{reference}/command-groups",
            get(list_checkout_command_groups).put(save_checkout_command_groups),
        )
        .route(
            "/checkouts/{reference}/commands/{id}/run",
            post(run_checkout_command),
        )
        .route(
            "/checkouts/{reference}/commands/{id}/launches",
            post(record_checkout_command_launch),
        )
        .route(
            "/checkouts/{reference}/commands/{id}/ai-run",
            post(routes::command_schedules::run_ai),
        )
        .route(
            "/checkouts/{reference}/command-runs",
            get(list_checkout_command_runs),
        )
        .route(
            "/checkouts/{reference}/command-runs/{id}",
            get(get_checkout_command_run),
        )
        .route(
            "/checkouts/{reference}/command-runs/{id}/cancel",
            post(cancel_checkout_command_run),
        )
        .route(
            "/checkouts/{reference}/views",
            get(list_checkout_custom_views).put(save_checkout_custom_views),
        )
        .route(
            "/checkouts/{reference}/ai-settings",
            get(get_checkout_ai_settings).put(put_checkout_ai_settings),
        )
        .route(
            "/checkouts/{reference}/permission-automation",
            get(get_checkout_permission_automation).put(put_checkout_permission_automation),
        )
        .route(
            "/checkouts/{reference}/permission-automation/migrate",
            post(migrate_checkout_permission_automation),
        )
        .route(
            "/checkouts/{reference}/terminal-settings",
            get(get_checkout_terminal_settings).put(put_checkout_terminal_settings),
        )
        .route(
            "/checkouts/{reference}/ticket-creation-settings",
            get(routes::ticket_creation_settings::get_checkout_ticket_creation_settings)
                .put(routes::ticket_creation_settings::put_checkout_ticket_creation_settings),
        )
        // HS2-RTPZFT: Project Settings › Automation's ordered rules.
        .route(
            "/checkouts/{reference}/automation-rules",
            get(routes::automation_rules::get_checkout_automation_rules)
                .put(routes::automation_rules::put_checkout_automation_rules),
        )
        // HS2-FK6PBA: the built-in automation rules and which of them the project turned on.
        .route(
            "/checkouts/{reference}/automation-built-ins",
            get(routes::automation_built_ins::get_checkout_automation_built_ins)
                .put(routes::automation_built_ins::put_checkout_automation_built_ins),
        )
        // HS2-Y3D3SW: the registered keys' provenance and scoped writes.
        .route(
            "/checkouts/{reference}/settings",
            get(routes::settings_registry::get_checkout_settings),
        )
        .route(
            "/checkouts/{reference}/settings/{key}",
            axum::routing::put(routes::settings_registry::put_checkout_setting)
                .delete(routes::settings_registry::delete_checkout_setting),
        )
        .route(
            "/checkouts/{reference}/time-zone-settings",
            get(routes::time_zone_settings::get_checkout_time_zone_settings)
                .put(routes::time_zone_settings::put_checkout_time_zone_settings),
        )
        .route(
            "/checkouts/{reference}/trash-settings",
            get(get_checkout_trash_settings).put(put_checkout_trash_settings),
        )
        .route(
            "/checkouts/{reference}/trash/purge-preview",
            get(preview_checkout_trash_purge),
        )
        .route(
            "/checkouts/{reference}/sources/{connection_id}",
            put(add_checkout_source).delete(remove_checkout_source),
        )
        .route(
            "/checkouts/{reference}/sources/{connection_id}/color",
            patch(set_checkout_source_color),
        )
        .route(
            "/checkouts/{reference}/sources/{connection_id}/relink",
            patch(relink_checkout_git_source),
        )
        .route(
            "/checkouts/{reference}/sources/{connection_id}/ticket-prefix",
            put(set_checkout_source_ticket_prefix),
        )
        .route(
            "/checkouts/{reference}/default-source",
            put(set_checkout_default_source),
        )
        // Project-owned ticket sources (HS2-SM9PM8): a project lists, creates, and edits
        // only the connections its checkout links.
        .route(
            "/checkouts/{reference}/provider-connections",
            get(list_checkout_provider_connections).post(create_checkout_provider_connection),
        )
        .route(
            "/checkouts/{reference}/provider-connections/{connection_id}",
            patch(update_checkout_provider_connection),
        )
        .route(
            "/checkouts/{reference}/provider-connections/{connection_id}/disabled",
            put(set_checkout_provider_connection_disabled),
        )
        .route(
            "/checkouts/{reference}/providers",
            get(list_checkout_providers),
        )
        .route(
            "/checkouts/{reference}/repository/status",
            get(checkout_repository_status),
        )
        .route(
            "/checkouts/{reference}/repository/freshness",
            post(check_checkout_repository_freshness),
        )
        .route(
            "/checkouts/{reference}/repository/size",
            get(checkout_repository_size),
        )
        .route(
            "/checkouts/{reference}/repository/sync",
            get(checkout_repository_sync).post(checkout_sync_repair),
        )
        .route(
            "/checkouts/{reference}/repository/compaction",
            get(checkout_repository_compaction).post(execute_checkout_repository_compaction),
        )
        .route(
            "/checkouts/{reference}/repository/attachment-repair",
            post(checkout_attachment_repair),
        )
        .route(
            "/checkouts/{reference}/repository/init",
            post(initialize_checkout_repository),
        )
        .route(
            "/checkouts/{reference}/repository/remote",
            post(configure_checkout_repository_remote),
        )
        .route(
            "/checkouts/{reference}/repository/files",
            get(checkout_repository_files),
        )
        .route(
            "/checkouts/{reference}/repository/commits",
            get(checkout_repository_commits),
        )
        .route(
            "/checkouts/{reference}/repository/review",
            post(open_checkout_repository_review),
        )
        .route(
            "/checkouts/{reference}/repository/files/action",
            post(checkout_repository_file_action),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/code-review",
            get(get_checkout_code_review).post(open_checkout_code_review),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/usage",
            get(get_checkout_ticket_usage),
        )
        .route(
            "/checkouts/{reference}/permissions/legacy",
            get(preview_checkout_legacy_permissions).delete(discard_checkout_legacy_permissions),
        )
        .route(
            "/checkouts/{reference}/permissions/legacy/invalidate",
            get(probe_checkout_legacy_permission_host).post(invalidate_checkout_legacy_permissions),
        )
        .route(
            "/checkouts/{reference}/guidance",
            get(get_checkout_guidance).post(update_checkout_guidance),
        )
        .route(
            "/checkouts/{reference}/guidance/batch-review",
            post(review_checkout_guidance_batch).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/checkouts/{reference}/guidance/rules/{source}/{rule}/preview",
            get(get_checkout_guidance_rule_preview),
        )
        .route(
            "/checkouts/{reference}/guidance/updates",
            get(get_checkout_guidance_updates),
        )
        .route(
            "/checkouts/{reference}/guidance/recommendations",
            get(get_checkout_guidance_recommendations)
                .post(decide_checkout_guidance_recommendation),
        )
        .route(
            "/checkouts/{reference}/guidance/recommendations/interview",
            get(get_checkout_guidance_interview_preview),
        )
        .route(
            "/checkouts/{reference}/guidance/recommendations/interview/open",
            post(open_checkout_guidance_interview),
        )
        .route(
            "/checkouts/{reference}/guidance/recommendations/interview/answer",
            post(submit_checkout_guidance_interview).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/checkouts/{reference}/guidance/updates/{source}/review",
            get(get_checkout_guidance_review),
        )
        .route(
            "/checkouts/{reference}/guidance/rulesync-updates",
            get(get_checkout_rulesync_updates),
        )
        .route(
            "/checkouts/{reference}/tickets",
            get(list_checkout_tickets).post(create_checkout_ticket),
        )
        .route(
            "/checkouts/{reference}/ticket-copies",
            post(checkout_ticket_copy_route),
        )
        .route(
            "/checkouts/{reference}/follow-up-links",
            post(link_checkout_follow_up),
        )
        .route(
            "/checkouts/{reference}/batch",
            post(batch_update_checkout_tickets),
        )
        .route(
            "/checkouts/{reference}/corrupt-tickets",
            get(list_checkout_corrupt_tickets),
        )
        .route(
            "/checkouts/{reference}/confidence-report",
            get(checkout_confidence_report),
        )
        .route("/checkouts/{reference}/analytics", get(checkout_analytics))
        .route("/checkouts/{reference}/activity", get(checkout_activity))
        .route(
            "/checkouts/{reference}/activity/current-diff",
            post(checkout_current_diff),
        )
        .route(
            "/checkouts/{reference}/phase-report",
            get(checkout_phase_report),
        )
        .route(
            "/checkouts/{reference}/corrupt-tickets/repair",
            post(create_corrupt_ticket_repair),
        )
        .route(
            "/checkouts/{reference}/corrupt-tickets/repair-attachment-names",
            post(repair_corrupt_ticket_attachment_names),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}",
            get(get_checkout_ticket).patch(update_checkout_ticket),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/note-doctor",
            get(get_checkout_ticket_note_doctor),
        )
        .route(
            "/checkouts/{reference}/note-doctor",
            get(get_checkout_note_doctor_sweep),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/notes/{note_id}/notify",
            post(routes::feedback_session::choose_feedback_session),
        )
        .route(
            "/checkouts/{reference}/claim-next",
            post(claim_checkout_next_ticket),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/claim",
            post(claim_checkout_ticket),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/release",
            post(release_checkout_ticket),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/renew",
            post(renew_checkout_ticket),
        )
        .route(
            "/checkouts/{reference}/claim-conflicts",
            post(take_checkout_claim_conflicts),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/duplicate-backlinks",
            get(get_checkout_ticket_duplicate_backlinks),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/close",
            post(close_checkout_ticket),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/restore",
            post(restore_checkout_ticket),
        )
        .route(
            "/checkouts/{reference}/trash/empty",
            post(empty_checkout_trash),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/assign",
            post(assign_checkout_ticket),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/attachments",
            post(add_checkout_ticket_attachment)
                .layer(DefaultBodyLimit::max(MAX_ATTACHMENT_BODY_BYTES))
                .patch(update_checkout_ticket_attachment_metadata),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/attachments/by-name/{filename}",
            get(get_checkout_ticket_attachment_by_name),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/attachments/by-name/{filename}/action",
            post(act_on_checkout_ticket_attachment_by_name),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/attachments/{attachment_id}",
            get(get_checkout_ticket_attachment)
                .put(update_checkout_ticket_attachment_annotations)
                .patch(rename_checkout_ticket_attachment)
                .delete(delete_checkout_ticket_attachment),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/attachments/{attachment_id}/markup",
            axum::routing::put(update_checkout_ticket_attachment_markup),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/attachments/{attachment_id}/original",
            get(get_checkout_ticket_attachment_original),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/attachments/{attachment_id}/thumbnail",
            get(get_checkout_ticket_attachment_thumbnail)
                .put(put_checkout_ticket_attachment_thumbnail)
                .layer(DefaultBodyLimit::max(MAX_VIDEO_POSTER_BODY_BYTES)),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/attachments/{attachment_id}/action",
            post(act_on_checkout_ticket_attachment),
        )
        .route(
            "/checkouts/{reference}/tickets/{id}/notes/{note_id}",
            delete(delete_checkout_ticket_note),
        )
        .route(
            "/stores/{store_id}/tickets",
            get(list_store_tickets).post(create_store_ticket),
        )
        .route(
            "/stores/{store_id}/tickets/{id}",
            get(get_store_ticket).patch(update_store_ticket),
        )
        .route(
            "/stores/{store_id}/tickets/{id}/close",
            post(close_store_ticket),
        )
        .route(
            "/stores/{store_id}/tickets/{id}/assign",
            post(assign_store_ticket),
        )
        // Provider-neutral aliases. Store routes remain compatibility shorthands for the
        // built-in git provider while clients migrate to `/providers/{connection_id}`.
        .route(
            "/providers/{connection_id}/tickets",
            get(list_provider_tickets).post(create_provider_ticket),
        )
        .route(
            "/providers/{connection_id}/tickets/queued",
            post(provider_write_behind::queue_jira_updates),
        )
        .route(
            "/providers/{connection_id}/outbox",
            get(provider_write_behind::list_jira_operations),
        )
        .route(
            "/providers/{connection_id}/outbox/{operation_id}",
            post(provider_write_behind::retry_jira_operation)
                .delete(provider_write_behind::discard_jira_operation),
        )
        .route(
            "/providers/{connection_id}/ai-feedback",
            get(list_provider_ai_feedback),
        )
        .route(
            "/providers/{connection_id}/tickets/{id}",
            get(get_provider_ticket).patch(update_provider_ticket),
        )
        .route(
            "/providers/{connection_id}/tickets/{id}/notes/{note_id}",
            delete(delete_provider_ticket_note),
        )
        .route(
            "/providers/{connection_id}/tickets/{id}/close",
            post(close_provider_ticket),
        )
        .route(
            "/providers/{connection_id}/tickets/{id}/restore",
            post(restore_provider_ticket),
        )
        .route(
            "/providers/{connection_id}/tickets/{id}/assign",
            post(assign_provider_ticket),
        )
        .route(
            "/providers/{connection_id}/tickets/{id}/assign-current",
            post(assign_provider_current_user),
        )
        .route(
            "/checkouts/{checkout}/providers/{connection_id}/tickets/{id}/advisory-claim",
            get(provider_advisory_claims::get_advisory_claim)
                .post(provider_advisory_claims::post_advisory_claim),
        )
        // HS2-JZ7RG9: process claims on a provider ticket through its connection's bound
        // claim backend (docs/36 §36.18).
        .route(
            "/checkouts/{checkout}/providers/{connection_id}/tickets/{id}/process-claim",
            get(provider_process_claims::get_process_claim),
        )
        .route(
            "/checkouts/{checkout}/providers/{connection_id}/tickets/{id}/process-claim/{action}",
            post(provider_process_claims::post_process_claim),
        )
        .route(
            "/providers/{connection_id}/tickets/{id}/not-working",
            post(report_provider_ticket_not_working)
                .layer(DefaultBodyLimit::max(MAX_ATTACHMENT_BODY_BYTES)),
        )
        .route(
            "/providers/{connection_id}/tickets/{id}/not-working-json",
            post(report_provider_ticket_not_working_json)
                .layer(DefaultBodyLimit::max(MAX_ATTACHMENT_BODY_BYTES)),
        )
        .route(
            "/provider-connections",
            get(list_provider_connections).post(create_provider_connection),
        )
        .route(
            "/provider-connections/{connection_id}",
            patch(update_provider_connection).delete(delete_provider_connection),
        )
        .route(
            "/provider-connections/{connection_id}/disabled",
            put(set_provider_connection_disabled),
        )
        .route(
            "/provider-connections/{connection_id}/endpoint-review",
            get(get_provider_endpoint_review),
        )
        .route(
            "/provider-connections/{connection_id}/recover",
            post(recover_github_connection),
        )
        // Machine-wide provider sign-ins and the projects using each (HS2-SM9PM8).
        .route("/accounts", get(list_accounts_route))
        .route("/accounts/{account}", delete(sign_out_account))
        .route(
            "/accounts/{account}/identity",
            post(identify_github_account),
        )
        .route(
            "/accounts/{account}/sources/{connection_id}",
            delete(remove_unused_account_source),
        )
        .route(
            "/accounts/{account}/github-repositories",
            get(list_account_github_repositories),
        )
        .route("/github-auth/device", post(start_github_device_auth))
        .route(
            "/github-auth/device/{session_id}",
            get(wait_github_device_auth).delete(cancel_github_device_auth),
        )
        .route(
            "/github-auth/device/{session_id}/repositories",
            get(list_github_auth_repositories),
        )
        .route("/provider-attachments/copy", post(copy_provider_attachment))
        // Authenticated application/protocol negotiation. `/health` intentionally remains
        // a small unauthenticated liveness probe.
        .route("/compatibility", get(compatibility))
        .route("/remote-identity", get(routes::remotes::identity))
        .route(
            "/remote-identity/credential-access",
            get(routes::remotes::credential_access),
        )
        .route("/remote-change/health", get(remote_change_runtime::health))
        .route("/remote-checkouts", get(routes::remotes::hosted_checkouts))
        .route(
            "/remotes",
            get(routes::remotes::list).post(routes::remotes::register),
        )
        .route(
            "/remotes/{id}",
            axum::routing::put(routes::remotes::review).delete(routes::remotes::revoke),
        )
        .route("/remotes/{id}/checkouts", get(routes::remotes::discover))
        // HS2-SW03MK: the machine read and the paired session of a remote, for a served
        // MCP `hotsheet_remotes` (loopback-only, as every `/remotes` route is).
        .route("/remotes/{id}/machine", post(routes::remotes::machine))
        .route("/remotes/{id}/session", get(routes::remotes::session))
        // HS2-5NH6E4: the same-machine bridge's private connection, so only this server
        // reads the machine's credential store.
        .route(
            "/remotes/{id}/bridge-connection",
            get(routes::remotes::bridge_connection),
        )
        .route("/remotes/{id}/renew", post(routes::remotes::renew))
        // HS2-3D8D6V: the orchestration lines of a remote checkout bound here, a long
        // poll by version (machine-local: every `/remotes` route is loopback-only).
        .route(
            "/remotes/{id}/checkouts/{checkout}/orchestration/target-lines",
            get(routes::orchestration::read),
        )
        .route(
            "/remote-checkouts/{checkout}/resolution",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{owner}/orchestration/inspect",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/targets",
            get(routes::orchestration::read)
                .post(routes::orchestration::write)
                .put(routes::orchestration::write),
        )
        // HS2-SHH7WW: each project with its sites and this machine's bindings.
        .route(
            "/checkouts/{owner}/orchestration/sites",
            // HS2-D4G81Q: POST is the same read with its actor in a body.
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/targets/{target}",
            axum::routing::patch(routes::orchestration::write).delete(routes::orchestration::write),
        )
        // HS2-NAA3HV: make a site the home of its project.
        .route(
            "/checkouts/{owner}/orchestration/targets/{target}/make-home",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/targets/{target}/binding",
            get(routes::orchestration::read)
                .put(routes::orchestration::write)
                .delete(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/targets/{target}/resolve",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{owner}/orchestration/targets/{target}/access",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/audit",
            get(routes::orchestration::read),
        )
        // HS2-CRBR8X: this machine's journal of the sessions orchestrators started and
        // stopped on it. Machine-local.
        .route(
            "/checkouts/{owner}/orchestration/hosted-audit",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{owner}/orchestration/policy",
            get(routes::orchestration::read).put(routes::orchestration::write),
        )
        // HS2-W27N1D: the project type (checked-in setting) and adding or removing a
        // project in one step (declaration plus this machine's binding).
        .route(
            "/checkouts/{owner}/orchestration/project-type",
            get(routes::orchestration::read).put(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/projects",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/projects/{target}",
            axum::routing::delete(routes::orchestration::write),
        )
        // HS2-92FJXM: this server's open checkouts, listed for and added by a client on
        // another machine; ordinary authenticated data behind the write fence.
        .route(
            "/checkouts/{owner}/orchestration/hosted-projects",
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        // HS2-0G80WD: and stop orchestrating one, the same way.
        .route(
            "/checkouts/{owner}/orchestration/hosted-projects/{target}",
            axum::routing::delete(routes::orchestration::write),
        )
        // HS2-TZJYKH: Start/Pause and one target's role sessions, each one edit of the
        // stored policy at its revision.
        .route(
            "/checkouts/{owner}/orchestration/policy/automatic",
            put(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/policy/role-sessions",
            put(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/policy/validate",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/policy/dry-run",
            post(routes::orchestration::write),
        )
        // HS2-XHQ1EH: permission requests and remembered rules (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/permissions",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{owner}/orchestration/permissions/{request}",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/permission-rules",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/permission-rules/{rule}",
            axum::routing::delete(routes::orchestration::write),
        )
        // HS2-JWV5S1: the retired grant and approval files (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/retired-permissions",
            get(routes::orchestration::read).delete(routes::orchestration::write),
        )
        // HS2-AZ15GA: orchestrating-side ticket operations (machine-local) and the hosted
        // half a local or remote orchestrator reaches (ordinary authenticated data).
        .route(
            "/checkouts/{owner}/orchestration/tickets/{operation}",
            post(routes::orchestration::write),
        )
        // HS2-EBHDSB: dispatch runs (machine-local) and the hosted exact claim.
        .route(
            "/checkouts/{owner}/orchestration/runs",
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/runs/{run}",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{owner}/orchestration/runs/{run}/{operation}",
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        // HS2-7QHWHJ: run events with cursor replay and a bounded wait.
        .route(
            "/checkouts/{owner}/orchestration/run-events",
            get(routes::orchestration::read),
        )
        // HS2-5JBYPV: gate reads. Linking, syncing and deployment requests are run
        // operations (`runs/{run}/{gates,gate-sync,deployments,reviews}`).
        .route(
            "/checkouts/{owner}/orchestration/gates",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{owner}/orchestration/gates/{gate}",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{checkout}/target-events",
            get(routes::orchestration::read),
        )
        // HS2-WBREDM: reconcile every unfinished run of the owner (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/run-reconcile",
            post(routes::orchestration::write),
        )
        // HS2-S13719: the progress and cost summary of the owner's runs (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/summary",
            get(routes::orchestration::read),
        )
        // HS2-J89JC7: the plan as dependency waves, a long poll by version (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/timeline",
            get(routes::orchestration::read),
        )
        // HS2-S3FKJ7: the orchestration lines of a target checkout's tickets, a long
        // poll by version (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/target-lines",
            get(routes::orchestration::read),
        )
        // HS2-KB2Y51: one push pass of this machine's lines to remote targets
        // (machine-local), and the hosted, display-only observations another machine
        // pushes for a checkout served here (ordinary authenticated project data).
        .route(
            "/checkouts/{owner}/orchestration/target-lines/push",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/target-line-observations",
            axum::routing::put(routes::orchestration::write),
        )
        // HS2-K8AJBK: the standing gate verdicts another machine pushes for a checkout
        // served here, keyed by the authenticated requester (ordinary project data).
        .route(
            "/checkouts/{owner}/target-gate-verdicts",
            axum::routing::put(routes::orchestration::write),
        )
        // HS2-AHG7HW: observed AI tool capacity (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/tool-capacity",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{owner}/orchestration/tool-capacity/signals",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/tool-capacity/select",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{checkout}/target-claims",
            post(routes::orchestration::write)
                .patch(routes::orchestration::write)
                .delete(routes::orchestration::write),
        )
        .route(
            "/checkouts/{checkout}/target-tickets",
            get(routes::orchestration::read)
                .post(routes::orchestration::write)
                .patch(routes::orchestration::write),
        )
        // HS2-G1PKK2: a long poll on the hosting machine's resource wait.
        .route(
            "/checkouts/{checkout}/target-resource-wait",
            get(routes::orchestration::read),
        )
        // HS2-D85G19: one bounded page of a hosted source's open tickets.
        .route(
            "/checkouts/{checkout}/target-tickets/list",
            get(routes::orchestration::read),
        )
        // HS2-B6236S: what one hosted ticket cost, identifiers and metrics only.
        .route(
            "/checkouts/{checkout}/target-tickets/cost",
            get(routes::orchestration::read),
        )
        // HS2-WN0MXZ: validation steps of an orchestration ticket (machine-local) and
        // the hosted execution of one step where the target lives.
        .route(
            "/checkouts/{owner}/orchestration/validations/{operation}",
            post(routes::orchestration::write),
        )
        // HS2-42TARA: the plan of prerequisites and its readiness (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/readiness/{operation}",
            post(routes::orchestration::write),
        )
        // HS2-ECWG50: the scheduler's plan, explanation, decision log and tick
        // (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/scheduler/{operation}",
            post(routes::orchestration::write),
        )
        // HS2-HCW7MD: Propose Plan and where planning stands (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/planning/{operation}",
            post(routes::orchestration::write),
        )
        // HS2-A4RVYA: plan templates and their applies (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/templates/{operation}",
            post(routes::orchestration::write),
        )
        // HS2-KXKA7X: scheduled and event triggers (machine-local).
        .route(
            "/checkouts/{owner}/orchestration/triggers/{operation}",
            post(routes::orchestration::write),
        )
        // HS2-KXKA7X: where a branch of a hosted checkout points, for a branch watch.
        .route(
            "/checkouts/{checkout}/target-branch-head",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{checkout}/target-validations",
            get(routes::orchestration::read)
                .post(routes::orchestration::write)
                // HS2-17ABM2: stop an execution.
                .delete(routes::orchestration::write),
        )
        // HS2-G3VAK4: a target's deploy script run here for an authorized gate.
        .route(
            "/checkouts/{checkout}/target-deployments",
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        // HS2-WDQZ37: a target's CI gate watched here for a remote orchestrator.
        .route(
            "/checkouts/{checkout}/target-gates",
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        // HS2-YYNW9F: the test profiles a hosted checkout offers, checked.
        .route(
            "/checkouts/{checkout}/target-validation-profiles",
            get(routes::orchestration::read),
        )
        // HS2-ZCR3Y7: kept step output by digest, machine-local.
        .route(
            "/checkouts/{checkout}/target-validation-output/{digest}",
            get(routes::orchestration::read),
        )
        // HS2-J8PRTV: this machine's capacity and its own admission answer, read when
        // asked; and the orchestrating side's gated reach to a target's machine.
        .route(
            "/checkouts/{checkout}/target-capacity",
            get(routes::orchestration::read),
        )
        // HS2-2CR7H3: one milestone of a hosted project with its members, for a plan
        // step that requires it.
        .route(
            "/checkouts/{checkout}/target-milestones",
            get(routes::orchestration::read),
        )
        // HS2-FJ6MDW: a hosted project's own speculation setting, alone.
        .route(
            "/checkouts/{checkout}/target-speculation",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{checkout}/target-admission",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/targets/{target}/capacity",
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/targets/{target}/admission",
            post(routes::orchestration::write),
        )
        // HS2-GDJXGZ: orchestrator-owned sessions (machine-local records) and the hosted
        // half that starts, lists and stops them on this machine's terminals.
        .route(
            "/checkouts/{owner}/orchestration/sessions",
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/sessions/{session}",
            get(routes::orchestration::read),
        )
        .route(
            "/checkouts/{owner}/orchestration/sessions/{session}/{operation}",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{owner}/orchestration/session-sync",
            post(routes::orchestration::write),
        )
        .route(
            "/checkouts/{checkout}/target-sessions",
            get(routes::orchestration::read)
                .post(routes::orchestration::write)
                .put(routes::orchestration::write)
                .patch(routes::orchestration::write)
                .delete(routes::orchestration::write),
        )
        // HS2-5P112Z: a project's home pool, read or joined for a worker on another
        // site of the project by the orchestrator that reaches both.
        .route(
            "/checkouts/{checkout}/target-pool",
            get(routes::orchestration::read).post(routes::orchestration::write),
        )
        // Resource claims (HS2-FMHH9Y): leases on named machine resources. `acquire` and
        // `wait` may park on the backend's release signal (a long poll).
        .route(
            "/resource-claims/{namespace}",
            get(routes::resource_claims::read),
        )
        .route(
            "/resource-claims/{namespace}/{resource}",
            get(routes::resource_claims::read),
        )
        .route(
            "/resource-claims/{namespace}/{resource}/acquire",
            post(routes::resource_claims::park),
        )
        .route(
            "/resource-claims/{namespace}/{resource}/wait",
            post(routes::resource_claims::park),
        )
        .route(
            "/resource-claims/{namespace}/{resource}/renew",
            post(routes::resource_claims::write),
        )
        .route(
            "/resource-claims/{namespace}/{resource}/release",
            post(routes::resource_claims::write),
        )
        // HS2-DJY6D4: the same routes for a checkout, whose project registry binds
        // namespaces over the machine's (`hotsheet-cli resource --project`).
        .route(
            "/checkouts/{reference}/resource-claims/{namespace}",
            get(routes::resource_claims::read),
        )
        .route(
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}",
            get(routes::resource_claims::read),
        )
        .route(
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}/acquire",
            post(routes::resource_claims::park),
        )
        .route(
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}/wait",
            post(routes::resource_claims::park),
        )
        .route(
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}/renew",
            post(routes::resource_claims::write),
        )
        .route(
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}/release",
            post(routes::resource_claims::write),
        )
        // HS2-VXGJTD: claim backend configurations and bindings (docs/36 §36.13), the
        // machine scope; the checkout family below adds a project's registry.
        .route(
            "/resource-claim-backends",
            get(routes::resource_claim_backends::list_machine_claim_backends),
        )
        .route(
            "/resource-claim-backends/configurations/{id}",
            axum::routing::put(routes::resource_claim_backends::put_machine_claim_backend)
                .delete(routes::resource_claim_backends::delete_machine_claim_backend),
        )
        .route(
            "/resource-claim-backends/configurations/{id}/test",
            post(routes::resource_claim_backends::test_machine_claim_backend),
        )
        .route(
            "/resource-claim-backends/configurations/{id}/key",
            post(routes::resource_claim_backends::machine_claim_backend_key),
        )
        .route(
            "/resource-claim-backends/namespaces/{namespace}",
            axum::routing::put(routes::resource_claim_backends::bind_machine_claim_namespace)
                .delete(routes::resource_claim_backends::unbind_machine_claim_namespace),
        )
        .route(
            "/resource-claim-backends/sources/{source}",
            axum::routing::put(routes::resource_claim_backends::bind_machine_claim_source)
                .delete(routes::resource_claim_backends::unbind_machine_claim_source),
        )
        // HS2-9DHKTF: remote-change connections and this checkout's bindings.
        .route(
            "/checkouts/{reference}/remote-change",
            get(routes::remote_change::list),
        )
        .route(
            "/checkouts/{reference}/remote-change/connections/{id}",
            axum::routing::put(routes::remote_change::put_connection)
                .delete(routes::remote_change::delete_connection),
        )
        .route(
            "/checkouts/{reference}/remote-change/connections/{id}/credential",
            axum::routing::put(routes::remote_change::put_credential)
                .delete(routes::remote_change::delete_credential)
                .layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/checkouts/{reference}/remote-change/connections/{id}/test",
            post(routes::remote_change::test_connection),
        )
        .route(
            "/checkouts/{reference}/remote-change/bindings",
            axum::routing::put(routes::remote_change::put_binding)
                .delete(routes::remote_change::delete_binding),
        )
        .route(
            "/checkouts/{reference}/resource-claim-backends",
            get(routes::resource_claim_backends::list_checkout_claim_backends),
        )
        .route(
            "/checkouts/{reference}/resource-claim-backends/configurations/{id}",
            axum::routing::put(routes::resource_claim_backends::put_checkout_claim_backend)
                .delete(routes::resource_claim_backends::delete_checkout_claim_backend),
        )
        .route(
            "/checkouts/{reference}/resource-claim-backends/configurations/{id}/test",
            post(routes::resource_claim_backends::test_checkout_claim_backend),
        )
        .route(
            "/checkouts/{reference}/resource-claim-backends/configurations/{id}/key",
            post(routes::resource_claim_backends::checkout_claim_backend_key),
        )
        .route(
            "/checkouts/{reference}/resource-claim-backends/namespaces/{namespace}",
            axum::routing::put(routes::resource_claim_backends::bind_checkout_claim_namespace)
                .delete(routes::resource_claim_backends::unbind_checkout_claim_namespace),
        )
        .route(
            "/checkouts/{reference}/resource-claim-backends/sources/{source}",
            axum::routing::put(routes::resource_claim_backends::bind_checkout_claim_source)
                .delete(routes::resource_claim_backends::unbind_checkout_claim_source),
        )
        // A client may supervise this process but never owns it: restart is accepted only
        // after mutation admission closes and all server-owned work is proven quiescent.
        .route("/lifecycle/quiescence", get(lifecycle_quiescence))
        .route("/lifecycle/restart", post(lifecycle_restart))
        // Cross-store resolve: a global ULID → its live instance in whichever store hosts
        // it (follows moved tombstones). HS2-87 / HS2-S4H2AM.
        .route("/resolve/{id}", get(resolve_ticket))
        // Permission round-trip (HS2-9R9YZW): list what a driven tool is blocked on, and
        // answer one (allow/deny + once/session/always).
        .route("/permissions", get(list_permissions))
        .route("/permissions/{id}", post(resolve_permission))
        .route(
            "/permissions/{id}/remember",
            post(remember_permission_after_allow),
        )
        // Raise a blocking permission request (the asking side — e.g. a Claude PreToolUse
        // hook), HS2-YMR9HE. Blocks until answered over the route-back, or times out.
        .route("/permissions/ask", post(ask_permission))
        .route("/permissions/bridge-probe", get(probe_permission_bridge))
        // Remembered answers: list, edit decisions, and revoke (HS2-JNHAYB, HS2-C057G5).
        .route(
            "/permissions/rules",
            get(list_permission_rules)
                .patch(update_permission_rule)
                .delete(revoke_permission_rule),
        )
        // What the server is currently driving (HS2-TCV3BF).
        .route("/connections", get(list_connections))
        // Push a message into a live AI terminal session (HS2-PEJ962, docs/13 §13.12).
        .route(
            "/connections/{id}/message",
            post(routes::session_messages::message_connection),
        )
        .route("/ai-tools", get(list_ai_tools))
        // Plugin dirs discovery skipped, with their load errors (HS2-YJCPD5).
        .route("/plugins/status", get(get_plugin_status))
        .route("/ai-settings", get(get_ai_settings).put(put_ai_settings))
        .route("/drive/connections", post(create_drive_connection))
        .route("/drive/sessions", get(list_drive_sessions))
        .route(
            "/checkouts/{reference}/ai/launch-availability",
            get(routes::launch_provider_order::read_launch_availability),
        )
        .route(
            "/checkouts/{reference}/drive/connections/{id}",
            delete(delete_drive_connection),
        )
        .route(
            "/checkouts/{reference}/drive/connections/{id}/provider-usage",
            get(routes::drive_provider_usage::read_drive_provider_usage),
        )
        .route("/drive/connections/{id}/turns", post(send_drive_turn))
        .route(
            "/drive/connections/{id}/interrupt",
            post(interrupt_drive_turn),
        )
        .route("/analytics/tickets", get(ticket_flow_summary))
        // Project-scoped reads for the machine host, which is anchored on an empty
        // bootstrap store (HS2-82A7A7).
        .route(
            "/stores/{store_id}/analytics/tickets",
            get(store_ticket_flow_summary),
        )
        .route("/stores/{store_id}/activity", get(list_store_activity))
        // Per-store live state for glance surfaces (HS2-JTTQMY).
        .route("/live-state", get(live_state::list_live_states))
        .route(
            "/stores/{store_id}/live-state",
            get(live_state::store_live_state),
        )
        // Recorded tokens in a window, read once when standby exits (HS2-ZTRF4Q).
        .route(
            "/stores/{store_id}/live-tokens",
            get(live_state::store_live_tokens),
        )
        // Persisted per-store state transitions and completion ticks (HS2-9AN4DN).
        .route("/live-history", get(live_history::get_live_history))
        .route("/analytics/usage", get(usage_metrics_summary))
        .route("/confidence-report", get(confidence_report))
        .route("/phase-report", get(phase_report))
        .route("/commands", get(list_commands).put(save_commands))
        .route(
            "/command-groups",
            get(list_command_groups).put(save_command_groups),
        )
        .route("/views", get(list_custom_views).put(save_custom_views))
        .route("/commands/{id}/run", post(run_command))
        .route("/commands/{id}/launches", post(record_command_launch))
        .route("/command-runs", get(list_command_runs))
        .route("/command-runs/{id}", get(get_command_run))
        .route("/command-runs/{id}/cancel", post(cancel_command_run))
        .route(
            "/notifications",
            get(list_notifications).post(publish_notification),
        )
        .route("/notifications/{id}/ack", post(acknowledge_notification))
        // Notifier plugins (HS2-R5HTZN): installed notifiers, machine-local channels and
        // rules, credential storage, test sends, and the delivery log.
        .route("/notifiers", get(list_notifiers))
        .route("/notification-config", get(get_notification_config))
        .route("/notification-link-base", put(put_notification_link_base))
        .route(
            "/notification-project-timing",
            put(put_notification_project_timing),
        )
        .route(
            "/notification-channels/{id}",
            put(put_notification_channel).delete(delete_notification_channel),
        )
        .route(
            "/notification-channels/{id}/secrets/{field}",
            put(put_notification_channel_secret),
        )
        .route(
            "/notification-channels/{id}/test",
            post(test_notification_channel),
        )
        .route(
            "/notification-channels/{id}/trust",
            post(trust_notification_channel),
        )
        .route(
            "/notification-rules/{id}",
            put(put_notification_rule).delete(delete_notification_rule),
        )
        .route(
            "/notification-deliveries",
            get(list_notification_deliveries),
        )
        .route("/tts/synthesize", post(synthesize_speech))
        .route(
            "/tts/providers",
            get(routes::project_tools::list_tts_providers),
        )
        .route("/tts/voices", get(routes::project_tools::list_tts_voices))
        // Terminals (HS2-A6R5QV): open a PTY, list them, feed input, read the scrollback,
        // kill one — the HTTP attach surface over the in-process TerminalManager.
        .route("/terminals", get(list_terminals).post(open_terminal))
        .route(
            "/terminal-settings",
            get(get_terminal_settings).put(put_terminal_settings),
        )
        // Machine-wide terminal memory limits with memory-derived defaults (HS2-Y5DYC0).
        .route(
            "/terminal-limits",
            get(get_terminal_limits).put(put_terminal_limits),
        )
        .route(
            "/terminal-limits/reconcile",
            post(reconcile_terminal_limits),
        )
        .route("/terminals/{id}", get(read_terminal).delete(kill_terminal))
        .route("/terminals/{id}/input", post(write_terminal))
        // Shared clear (HS2-HA0Z3A): the replay restarts at the cursor's line for every viewer.
        .route("/terminals/{id}/clear", post(clear_terminal))
        .route("/terminals/{id}/name", put(rename_terminal))
        // HS2-H3S7YQ: choose or clear the project's feedback-primary AI session.
        .route(
            "/terminals/{id}/feedback-primary",
            put(choose_feedback_primary).delete(clear_feedback_primary),
        )
        .route(
            "/terminals/{id}/halt",
            post(halt_terminal).delete(clear_terminal_halt),
        )
        .route(
            "/terminals/{id}/question",
            post(ask_terminal_question)
                .get(poll_terminal_question_answer)
                .delete(resolve_terminal_question),
        )
        .route(
            "/terminals/{id}/question/answer",
            post(answer_terminal_question),
        )
        .route(
            "/terminals/{id}/ai-connection",
            post(connect_terminal_ai).delete(disconnect_terminal_ai),
        )
        .route("/terminals/{id}/claude-turn", post(report_claude_turn))
        .route(
            "/terminals/{id}/provider-usage",
            get(routes::terminals::provider_usage::read_terminal_provider_usage)
                .post(routes::terminals::provider_usage::report_claude_status_line)
                .layer(axum::extract::DefaultBodyLimit::max(8192)),
        )
        // Interactive Claude terminal sessions narrate their turns and tools (HS2-5YCGH5).
        .route(
            "/terminals/{id}/claude-activity",
            post(report_claude_activity),
        )
        // A Codex session's PreToolUse hook reads its worker's lost claims (HS2-23G0Z8).
        .route(
            "/terminals/{id}/claim-notices",
            post(routes::terminals::take_claim_notices),
        )
        // Claude subagent hooks from any session count as live progress (HS2-X0ZSZ8).
        .route(
            "/ai-hooks/subagent-progress",
            post(routes::subagent_progress::report_subagent_progress),
        )
        // Live hotsheet-mcp presence leases (HS2-HNXE38).
        .route(
            "/mcp-presence",
            get(routes::mcp_presence::list_mcp_presence)
                .post(routes::mcp_presence::put_mcp_presence),
        )
        .route(
            "/mcp-presence/{lease}",
            delete(routes::mcp_presence::delete_mcp_presence),
        )
        // Activity timeline (HS2-KP31ZE): ingest a tool's activity event, and read the
        // per-ticket/session "what happened" window (docs/15). The Announcer/timeline consumer.
        .route("/activity", get(list_activity).post(ingest_activity))
        // Ephemeral store-level announcement broadcast over the WS bus (HS2-HHDNTH) — not
        // persisted, live subscribers only.
        .route("/announce", post(post_announce))
        // HS2-G3HJZH: the machine-wide AI importance and wording switches for milestones.
        .route(
            "/announcer/settings",
            get(announcer_milestones::get_announcer_settings)
                .put(announcer_milestones::put_announcer_settings),
        )
        // The server host's health and its machine-wide thresholds (HS2-DTAVQA). Crossings
        // push as `host_health` change events; clients re-read this on each one.
        .route("/host-health", get(host_health::routes::get_host_health))
        .route("/host-health/provider-usage", get(provider_usage::snapshot))
        .route(
            "/host-health/provider-usage/api-throughput",
            post(provider_usage::report_throughput).layer(DefaultBodyLimit::max(8192)),
        )
        // HS2-CAJY7Q: read the configured API billing shares again, in the background.
        .route(
            "/host-health/provider-usage/refresh",
            post(provider_billing::refresh),
        )
        // The live CPU long poll (HS2-CPFBWP): answers when the fast sampler has a newer frame.
        .route("/host-health/cpu", get(host_health::live_cpu::get_live_cpu))
        .route(
            "/host-health/hardware",
            get(host_health::live_hardware::get_live_hardware),
        )
        // Include or ignore a detected disk (HS2-NHK8V8).
        .route(
            "/host-health/disks",
            axum::routing::put(host_health::routes::put_host_health_disk)
                .post(host_health::routes::post_host_health_disk)
                .delete(host_health::routes::delete_host_health_disk),
        )
        .route(
            "/host-health/thresholds",
            get(host_health::routes::get_host_health_thresholds)
                .put(host_health::routes::put_host_health_thresholds),
        )
        // Machine-wide standby settings (HS2-EQVZTZ): idle entry on/off and its threshold.
        .route(
            "/standby-settings",
            get(routes::standby::get_standby_settings).put(routes::standby::put_standby_settings),
        )
        // The CLI announces its headless standby writes here (HS2-A5BTTK); a `PUT` announces
        // itself. Both push a `standby_settings` change event.
        .route(
            "/standby-settings/changed",
            post(routes::standby::standby_settings_changed),
        )
        // Machine-wide feature-area choices (HS2-3GJZGG): which non-core areas clients show.
        .route(
            "/feature-settings",
            get(routes::features::get_feature_settings).put(routes::features::put_feature_settings),
        )
        // The CLI announces its headless feature writes here; a `PUT` announces itself. Both push a
        // `feature_settings` change event.
        .route(
            "/feature-settings/changed",
            post(routes::features::feature_settings_changed),
        )
        // A CLI write asks the host to sync the one store it committed to (HS2-D9ZGAE).
        .route("/sync/kick", post(routes::sync_kick::post_sync_kick))
        // Inside authentication: an authenticated response names the change cursor it was
        // served at, so a client can replay what its read may have missed (HS2-SQKJYG).
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            events::stamp_change_cursor,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_secret,
        ));

    Router::new()
        .route("/health", get(health))
        .route("/remote-auth/pair", post(routes::remote_auth::pair))
        .route("/remote-auth/redeem", post(routes::remote_auth::redeem))
        .route("/remote-auth/me", get(routes::remote_auth::me))
        .route("/remote-auth/rotate", post(routes::remote_auth::rotate))
        .route(
            "/remote-auth/renewal",
            post(routes::remote_auth::request_renewal),
        )
        .route("/remote-auth/logout", post(routes::remote_auth::logout))
        // Device management authorizes itself: the machine secret from the trusted host, or an
        // admin browser session whatever its read role (HS2-DXM0YN).
        .route("/remote-auth/owner", get(routes::remote_auth::owner_list))
        .route(
            "/remote-auth/owner/changes",
            get(routes::remote_auth::owner_changes),
        )
        .route(
            "/remote-auth/owner/approve",
            post(routes::remote_auth::approve),
        )
        .route(
            "/remote-auth/owner/reject",
            post(routes::remote_auth::reject),
        )
        .route(
            "/remote-auth/owner/devices/{id}",
            patch(routes::remote_auth::change).delete(routes::remote_auth::revoke),
        )
        .route(
            "/remote-auth/owner/devices/{id}/renew",
            post(routes::remote_auth::renew),
        )
        .route(
            "/remote-auth/owner/revoke-all",
            post(routes::remote_auth::revoke_all),
        )
        // HS2-MSXYJN: mTLS certificates, managed beside paired sessions with the same check.
        .route(
            "/remote-auth/owner/certificates/{name}",
            patch(routes::certificates::owner_change).delete(routes::certificates::owner_revoke),
        )
        .route(
            "/remote-auth/owner/certificates/{name}/renew",
            post(routes::certificates::owner_renew),
        )
        // HS2-6GZ1XX: Download Renewal, one-time and host or local-grant only.
        .route(
            "/remote-auth/owner/certificates/{name}/export",
            post(routes::certificates::owner_export),
        )
        // HS2-KQ8NEP: the same one-time export as a password-protected .p12 package.
        .route(
            "/remote-auth/owner/certificates/{name}/export-p12",
            post(routes::certificates::owner_export_p12),
        )
        .route("/remote-auth/owner/enrollment", post(enrollment::start))
        .route(
            "/remote-auth/owner/enrollment/{id}",
            axum::routing::delete(enrollment::cancel),
        )
        .route(
            "/remote-auth/owner/host-certificate/renew",
            post(routes::certificates::owner_renew_host),
        )
        // A device asks for, and collects, its own certificate renewal over mTLS; the verified
        // handshake fingerprint is its only identity here.
        .route(
            "/cert-renewal",
            get(routes::certificates::device_status).post(routes::certificates::device_request),
        )
        .route(
            "/cert-renewal/fetch",
            post(routes::certificates::device_fetch),
        )
        // HS2-9RNVS5: a browser's one-time `.p12` of the same renewal.
        .route(
            "/cert-renewal/fetch-p12",
            post(routes::certificates::device_fetch_p12),
        )
        // GitHub authenticates with its per-hook HMAC, never the local server bearer.
        .route(
            "/webhooks/github/{connection_id}",
            post(github_webhooks::receive)
                .layer(DefaultBodyLimit::max(github_webhooks::MAX_WEBHOOK_BYTES)),
        )
        // Jira and GitLab authenticate with the source's own key (HS2-J3N1TR).
        .route(
            "/webhooks/jira/{connection_id}",
            post(provider_webhooks::receive_jira)
                .layer(DefaultBodyLimit::max(github_webhooks::MAX_WEBHOOK_BYTES)),
        )
        .route(
            "/webhooks/gitlab/{connection_id}",
            post(provider_webhooks::receive_gitlab)
                .layer(DefaultBodyLimit::max(github_webhooks::MAX_WEBHOOK_BYTES)),
        )
        // A renewal token is the only credential here (HS2-FMHH9Y): it renews or releases
        // its own claim, so a task with no server secret (inside a VM) can keep its lease.
        .route(
            "/resource-claim-token/{action}",
            post(routes::resource_claims::token).layer(DefaultBodyLimit::max(1024)),
        )
        // Live terminal attach (HS2-XTTTMV): a WebSocket that replays the scrollback then
        // streams new PTY output + forwards the viewer's input. Query-param auth (a WS
        // upgrade can't set headers from a browser).
        .route("/terminals/{id}/attach", get(attach_terminal))
        // The shared real-time channels (HS2-78H260), the only change transport (HS2-WFNQKA):
        // the machine secret as a query param or header, a device certificate, or a remote
        // browser session.
        .route("/rt/{channel}/ws", get(realtime::routes::channel_socket))
        .route("/rt/{channel}/poll", get(realtime::routes::channel_poll))
        .merge(protected)
        // Run every non-streaming handler on the blocking pool so sync store work (file I/O,
        // flock and mutex waits, SQLite) never occupies an async worker (HS2-9Z0Q8N).
        .layer(middleware::from_fn(blocking_offload::offload))
        // Answer 500 instead of dropping the connection when a handler panics, including on
        // the streaming and long-wait routes the offload leaves on the async workers
        // (HS2-GSW2AA). Inside the timing layer, so a panicking request is still timed.
        .layer(middleware::from_fn(catch_panic::catch_panic))
        // Warn on any request over its local latency budget (HS2-0DH8ZS).
        .layer(middleware::from_fn(request_timing::time_request))
        .with_state(state)
}

// ---- helpers ---------------------------------------------------------------------

fn now() -> Timestamp {
    Timestamp::from_datetime(OffsetDateTime::now_utc())
}

/// Parse an enum value from its wire string via serde (so it matches serialization).
fn opt_parse<T: serde::de::DeserializeOwned>(s: Option<&str>) -> Result<Option<T>, ApiError> {
    match s {
        None => Ok(None),
        Some(s) => serde_json::from_value(serde_json::Value::String(s.to_string()))
            .map(Some)
            .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, format!("invalid value '{s}'"))),
    }
}

fn initial_status(value: Option<&str>) -> Result<Status, ApiError> {
    let status = opt_parse(value)?.unwrap_or_default();
    match status {
        Status::NotStarted | Status::Started | Status::Backlog => Ok(status),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!(
                "status '{}' cannot be used when creating a ticket",
                value.unwrap_or_default()
            ),
        )),
    }
}

#[cfg(test)]
mod terminal_permission_route_tests {
    use super::AppState;
    use crate::routes::terminals::OpenTerminalReq;
    use crate::routes::terminals::launch::{
        terminal_permission_project, terminal_permission_route_env,
    };
    use hotsheet_ticketing::{FsStore, StoreMetadata, checkouts::CheckoutRegistry};

    fn request(cwd: Option<String>) -> OpenTerminalReq {
        OpenTerminalReq {
            command: None,
            shell_command: None,
            args: Vec::new(),
            cwd,
            id: None,
            connect: None,
            native_auth_profile: None,
            model: None,
            effort: None,
            session_role: None,
            initial_prompt: None,
            launch_within_ms: None,
            continue_from: None,
        }
    }

    #[test]
    fn every_terminal_route_carries_the_secret_project_and_server_once_known() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(root.path(), &StoreMetadata::new("HS")).unwrap();
        let machine_home = root.path().join("isolated-machine-home");
        let state = AppState::new(store.clone(), "secret".into())
            .unwrap()
            .with_machine_home(&machine_home);
        let value = |env: &[(String, String)], key: &str| {
            env.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        };

        // Before the listener URL is known the tool can't reach the server, so no route.
        let env = terminal_permission_route_env(&state, &request(None), "term-1");
        assert_eq!(value(&env, "HOTSHEET_SECRET").as_deref(), Some("secret"));
        assert_eq!(
            value(&env, "HOTSHEET_TERMINAL_ID").as_deref(),
            Some("term-1")
        );
        assert_eq!(
            value(&env, "HOTSHEET_PROJECT"),
            Some(store.root().display().to_string())
        );
        assert_eq!(
            value(&env, "HOTSHEET_HOME"),
            Some(machine_home.display().to_string())
        );
        assert_eq!(value(&env, "HOTSHEET_SERVER"), None);

        state.set_terminal_server_url("http://127.0.0.1:4175".into());
        let env = terminal_permission_route_env(&state, &request(None), "term-1");
        assert_eq!(
            value(&env, "HOTSHEET_HOME"),
            Some(machine_home.display().to_string())
        );
        assert_eq!(
            value(&env, "HOTSHEET_SERVER").as_deref(),
            Some("http://127.0.0.1:4175")
        );
    }

    #[test]
    fn terminal_uses_its_checkout_project_instead_of_the_primary_server_store() {
        let root = tempfile::tempdir().unwrap();
        let primary =
            FsStore::init_git(root.path().join("primary.hs2"), &StoreMetadata::new("HS")).unwrap();
        let project = root.path().join("domotion");
        std::fs::create_dir_all(project.join("nested")).unwrap();
        let project_store =
            FsStore::init_git(root.path().join("domotion.hs2"), &StoreMetadata::new("DM")).unwrap();
        let registry_path = root.path().join("checkouts.json");
        CheckoutRegistry::new(&registry_path)
            .register(
                &project,
                None,
                None,
                vec![project_store.root().to_path_buf()],
            )
            .unwrap();
        let state = AppState::new(primary, "secret".into())
            .unwrap()
            .with_checkout_registry(registry_path);
        let req = request(Some(project.join("nested").display().to_string()));
        let expected = hotsheet_sync::paths::canonicalize(&project)
            .unwrap()
            .display()
            .to_string();
        assert_eq!(terminal_permission_project(&state, &req), expected);
        let env = terminal_permission_route_env(&state, &req, "term-1");
        assert!(env.contains(&("HOTSHEET_PROJECT".into(), expected)));
        let checkout = state
            .checkout_registry
            .resolve(project.to_str().unwrap())
            .unwrap();
        assert!(env.contains(&(
            "HOTSHEET_PERMISSION_PROJECT".into(),
            checkout.permission_identity()
        )));
    }
}

#[cfg(test)]
mod startup_bridge_tests {
    use crate::watcher::startup_bridge_config;
    use notify::{RecursiveMode, Watcher};
    use std::time::{Duration, SystemTime};

    /// The bridge must report an edit whose mtime lands in the same second as the previous
    /// scan (HS2-XAHR91); an mtime-only poller reports nothing until the next second's write.
    #[test]
    fn the_startup_bridge_sees_an_edit_within_the_same_mtime_second() {
        let dir = tempfile::tempdir().unwrap();
        let ticket = dir.path().join("ticket.md");
        let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let write = |text: &str| {
            std::fs::write(&ticket, text).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&ticket)
                .unwrap()
                .set_modified(stamp)
                .unwrap();
        };
        write("first");
        let (tx, rx) = std::sync::mpsc::channel();
        let mut bridge = notify::PollWatcher::new(
            move |res: notify::Result<notify::Event>| {
                let _ = tx.send(res);
            },
            startup_bridge_config(),
        )
        .unwrap();
        bridge.watch(dir.path(), RecursiveMode::Recursive).unwrap();
        // Let the initial scan record the file, then drain anything it reported.
        std::thread::sleep(Duration::from_millis(400));
        while rx.try_recv().is_ok() {}

        write("second, same mtime second");
        let seen = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("the bridge should report a same-second edit")
            .unwrap();
        assert!(
            seen.paths.iter().any(|path| path.ends_with("ticket.md")),
            "{seen:?}"
        );
    }
}

#[cfg(test)]
mod ai_terminal_tool_tests {
    use crate::routes::terminals::ai_terminal_tool;
    use hotsheet_terminals::TerminalKind;

    /// The tool comes only from an `ai` terminal's `<tool>-<id>` worker id (HS2-HZK0NK).
    #[test]
    fn recovers_the_tool_from_an_ai_terminal_worker_id() {
        assert_eq!(
            ai_terminal_tool(TerminalKind::Ai, Some("claude-01ABC"), "01ABC").as_deref(),
            Some("claude")
        );
        // Tool names may themselves contain dashes.
        assert_eq!(
            ai_terminal_tool(TerminalKind::Ai, Some("kind-agent-ai"), "ai").as_deref(),
            Some("kind-agent")
        );
        assert_eq!(
            ai_terminal_tool(TerminalKind::Shell, Some("claude-01ABC"), "01ABC"),
            None
        );
        assert_eq!(ai_terminal_tool(TerminalKind::Ai, None, "01ABC"), None);
        assert_eq!(
            ai_terminal_tool(TerminalKind::Ai, Some("claude-other"), "01ABC"),
            None
        );
        assert_eq!(
            ai_terminal_tool(TerminalKind::Ai, Some("-01ABC"), "01ABC"),
            None
        );
    }
}

#[cfg(test)]
mod permission_startup_tests;
