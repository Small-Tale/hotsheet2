//! Hot Sheet 2 ticketing engine — git store + index + watch + query + coordination.
//!
//! The ticketing engine is independent of plugin, AI-tool and terminal crates
//! (`docs/12-code-organization-and-testing.md` §12.2.1). Its public API is
//! **synchronous** (docs/09 §9.12). Deterministic operations such as ticket ID
//! minting can take injected [`ports`]. The filesystem-backed store and sync
//! workflows also access the filesystem and Git, generate store IDs and read time.

use hotsheet_model::Ulid;

pub mod activity;
pub mod activity_distillation;
pub mod actor;
pub mod advisory_claim;
pub mod advisory_claim_ledger;
pub mod advisory_claim_v2;
pub mod analytics;
pub mod annotation_activity;
pub mod announcer_ai;
pub mod announcer_milestones;
pub mod automation;
pub mod automation_built_ins;
pub mod calibration;
pub mod checkout_order;
pub mod checkout_page;
pub mod claim_backends;
pub mod claim_cache;
pub mod claim_codec;
pub mod claim_gate;
pub mod claim_host;
pub mod claim_port;
mod claim_release;
pub mod completion_remote;
pub mod corrupt_cache;
pub mod corrupt_repair;
pub mod credential_resolution;
pub mod digest_schedule;
pub mod distclaim;
pub mod distwork;
pub mod features;
pub mod git;
mod git_discovery;
pub mod git_history;
pub mod github_endpoint;
pub mod gitref_cas;
pub mod groups;
pub mod host_health;
pub mod host_health_disks;
pub mod identity;
pub mod image_crop;
pub mod lifecycle;
pub mod line_endings;
pub mod live_history;
pub mod machine_home;
pub mod managed_commission;
pub mod managed_completion;
pub mod merge;
pub mod merge_driver;
pub mod metrics;
pub mod milestone_git;
pub mod milestone_project;
pub mod milestone_rollup;
pub mod milestones;
pub mod note_doctor_checkout;
pub mod ops;
pub mod orchestration;
pub mod overlay;
pub mod permission_automation;
pub mod phase_report;
pub mod phase_timing;
pub mod plugin_digest;
pub mod ports;
/// HS2-SHA5NM: pull request wake signals a server publishes for the coordinator.
pub mod pr_signals;
pub mod pricing;
pub mod project_gitignore;
pub mod project_time_zone;
pub mod provider;
pub mod provider_auth_profiles;
pub mod provider_kind;
pub mod provider_outbox;
pub mod provider_trash;
pub mod provider_usage;
pub mod provisional;
pub mod registry;
pub mod remote_servers;
pub mod roster;
pub mod saved_views;
pub mod screensaver;
pub mod search_expression;
pub mod secrets;
pub mod settings;
pub mod settings_registry;
pub mod setup_refresh;
pub mod slash_path;
pub mod standby;
pub mod store;
pub mod store_git;
pub mod store_transactions;
pub mod sync;
pub mod sync_ai;
pub mod sync_attachment_repair;
pub mod sync_health;
pub mod sync_locks;
mod sync_managed;
pub mod sync_replay;
pub mod sync_saved_writes;
pub mod sync_stale_locks;
pub mod terminal_limits;
pub mod watch_proofs;
pub mod wire;
pub mod zone_database;

#[cfg(windows)]
mod windows_file_identity;
pub mod worklist;
pub use activity::{
    ActivityEvent, ActivityKind, ActivityVolumeGuard, ActivityVolumePolicy, Importance,
    TimelineFilter,
};
pub use activity_distillation::{
    ActivityWindowProvenance, CandidateTrigger, DeterministicActivitySummarizer,
    DistillationPipeline, DistillationPolicy, DistillationRequest, DistilledActivityNote,
    LocalActivitySummarizer, SafeActivityEvent, write_distilled_note,
};
pub use auto_context::{AutoContextEntry, AutoContextSource, TicketAutoContext};
pub use claim_cache::ClaimCandidateCache;
pub use corrupt_cache::CorruptTicketCache;
pub use distclaim::{ClaimMarker, ClaimResult, DistError};
pub use file_lock::FileLock;
pub use identity::{ME, current_user_email, current_user_name, resolve_me};
pub use lifecycle::{LifecycleFacts, TicketLifecycle, parse_lifecycle_list};
pub use merge::{BodyMerge, MergeOutcome, merge_added_tickets, merge_tickets};
pub use metrics::{Rollup, UsageEvent};
pub use ops::{NewTicket, OpError, SortKey, TicketCollection, TicketPatch, TicketQuery};
pub use overlay::LocalOverlay;
pub use ports::{Clock, Rng};
pub use provider::{
    AiFeedbackRecord, CopyOptions, GitProvider, MACHINE_STORE_CONFIG_DIR, MutationContext,
    NotWorkingReport, PROVIDER_CONFIG_FILE, PROVIDER_MIGRATION_FILE, ProjectTicketRef,
    ProviderCapabilities, ProviderConfigRegistry, ProviderConfigSeed, ProviderConnection,
    ProviderDescriptor, ProviderDraft, ProviderError, ProviderEvidence, ProviderKeysetItem,
    ProviderKeysetPage, ProviderMigrationEntry, ProviderMigrationLedger, ProviderMigrationReport,
    ProviderMigrationStore, ProviderMigrationWarning, ProviderMigrationWarningKind,
    ProviderMutationTiming, ProviderPatch, ProviderRegistry, ProviderTicketPage,
    ProviderTicketSummary, TicketProvider, TicketRef, TransferError, TransferOutcome,
    TransferProvenance, compare_provider_tickets, copy_between, copy_between_with,
    filter_provider_ticket_page, generate_connection_id, git_connection_id,
    git_connection_id_for_root, keyset_page_from_native_pages, keyset_page_from_rows,
    legacy_store_provider_config_path, machine_provider_config_path,
    migrate_machine_provider_config, move_between, provider_group_matches,
    provider_migration_ledger_path, provider_text_matches, store_config_key, timestamp_in_range,
    unbounded_query,
};
pub use provider_kind::{ProviderIdentity, ProviderKind};
pub use provider_trash::{
    ProviderPurgeOutcome, ProviderTrashPurge, RetainedTrashTicket, purge_provider_trash,
};
pub use registry::StoreRegistry;
pub use roster::{Person, Roster, merge_rosters};
pub use secrets::{
    ChangeFailure, KeyMetadata, KeyMetadataCacheObservation, KeyRecovery, KeyRecoveryOutcome,
    KeyRegistry, OsKeychain, ScopedOsKeychain, SecretError, SecretStore,
    key_metadata_cache_observation, resolve_setting_secret,
};
pub use settings::{
    AUTO_GROUP_NEW_TICKETS_SETTING, DEFAULT_AUTO_GROUP_NEW_TICKETS,
    DEFAULT_INHERIT_GLOBAL_SHELL_HISTORY, DEFAULT_TRASH_CLEANUP_DAYS,
    INHERIT_GLOBAL_SHELL_HISTORY_SETTING, Scope, Settings, SettingsError,
    TRASH_CLEANUP_DAYS_SETTING, parse_trash_cleanup_days,
};
pub use slash_path::slash_path;
pub use store::{
    AtomicAttachment, AttachmentNameRepairReport, AttachmentNameRepairSummary, AttachmentRename,
    AttachmentRenameSummary, CorruptAttachmentNameRepair, CorruptTicket, DEFAULT_TICKET_PREFIX,
    FsStore, MANAGED_COMPLETION_REQUIRED, ManagedCompletionMode, RefusedAttachmentSummary,
    RefusedAttachmentTicket, RepairedAttachmentSummary, RepairedAttachmentTicket, RepairedPayload,
    STORE_METADATA_FILE, STORE_SCHEMA_VERSION, StoreError, StoreListing, StoreMetadata,
    UNSAFE_ATTACHMENT_FILENAME_CODE, flush_background_commits, normalize_ticket_prefix,
    recover_ticket_identity, take_headless_published_stores,
};
pub use sync::{SyncReport, sync_once};
pub use sync_health::{SyncHealth, SyncState};
pub use wire::{ApiNote, ApiTicket, TicketRow};

/// Mint a new ticket ULID from an injected clock + rng.
///
/// Supplied time and randomness make this operation deterministic in tests
/// (`docs/12` §12.1). ULIDs are k-sortable and can be minted offline without a
/// central sequence (`docs/02` §2.4).
pub fn mint_ulid(clock: &dyn Clock, rng: &mut dyn Rng) -> Ulid {
    Ulid::from_parts(clock.now_ms(), rng.next_u128())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeClock(u64);
    impl Clock for FakeClock {
        fn now_ms(&self) -> u64 {
            self.0
        }
    }

    struct FakeRng(u128);
    impl Rng for FakeRng {
        fn next_u128(&mut self) -> u128 {
            self.0
        }
    }

    #[test]
    fn mint_ulid_uses_injected_clock_and_rng() {
        let clock = FakeClock(1_469_922_850_259);
        let mut rng = FakeRng(0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10);

        let a = mint_ulid(&clock, &mut rng);
        let b = mint_ulid(&clock, &mut rng);

        assert_eq!(
            a, b,
            "same clock+rng → same ULID under fakes (deterministic)"
        );
        assert_eq!(
            a.timestamp_ms(),
            1_469_922_850_259,
            "timestamp portion reflects the injected clock"
        );
    }
}
pub mod accounts;
pub mod auto_context;
pub mod checkout_removal;
pub mod checkouts;
pub mod command_cleanup;
pub mod command_schedules;
pub mod commands;
pub mod connection_removal;
mod file_lock;
pub mod github_origin;
pub mod remote_freshness;
pub mod repository_compaction;
pub mod repository_setup;
pub mod repository_size;
pub mod repository_status;
mod settings_locks;
